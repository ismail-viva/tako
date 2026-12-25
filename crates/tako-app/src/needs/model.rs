//! The Needs you screen's model: takod's pending approvals, oldest first, and
//! what each decision key means for each approval type. Pure, so every type's decisions are
//! tested without a window.

use tako_proto::approval::{ApprovalRow, DecideParams};

use crate::dashboard::model::approval_label;

/// The three decision keys: a (approve), c (ask for changes) and x (deny).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    /// The primary decision (a).
    Approve,
    /// The secondary decision (c).
    Changes,
    /// Reject or deny (x).
    Reject,
}

/// The footer of one approval: the buttons it has and the note field's hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Buttons {
    /// a.
    pub(crate) primary: &'static str,
    /// c, when the type has one.
    pub(crate) secondary: Option<&'static str>,
    /// x, when the type has one.
    pub(crate) reject: Option<&'static str>,
    /// What the note field asks for.
    pub(crate) note_hint: &'static str,
}

/// The buttons for an approval type, from the data model's decisions per type.
#[must_use]
pub(crate) fn buttons(kind: &str) -> Buttons {
    match kind {
        "problem" => Buttons {
            primary: "Try again",
            secondary: Some("Send back with a note"),
            reject: Some("Cancel task"),
            note_hint: "What should be done differently?",
        },
        "merge" => Buttons {
            primary: "Merge",
            secondary: Some("Ask for changes"),
            reject: Some("Reject"),
            note_hint: "What should change?",
        },
        "plan" => Buttons {
            primary: "Approve plan",
            secondary: Some("Ask for changes"),
            reject: None,
            note_hint: "What should change in the plan?",
        },
        "task" => Buttons {
            primary: "Start",
            secondary: Some("Ask for changes"),
            reject: Some("Reject"),
            note_hint: "Your answers, or what the Writer should change",
        },
        "permission" => Buttons {
            primary: "Allow once",
            secondary: None,
            reject: Some("Deny"),
            note_hint: "A note for the task (optional)",
        },
        "clarification" => Buttons {
            primary: "Send answer",
            secondary: None,
            reject: None,
            note_hint: "Your answer, or pick an option",
        },
        "blocker" => Buttons {
            primary: "Send guidance",
            secondary: Some("Acknowledge"),
            reject: None,
            note_hint: "Guidance for the agent",
        },
        // `work`: a stage of the workflow.
        _ => Buttons {
            primary: "Approve",
            secondary: Some("Ask for changes"),
            reject: Some("Reject"),
            note_hint: "What should change?",
        },
    }
}

/// The pending approvals, oldest first.
#[must_use]
pub(crate) fn rows(list: &[ApprovalRow]) -> Vec<&ApprovalRow> {
    let mut rows: Vec<_> = list.iter().filter(|a| a.status == "pending").collect();
    rows.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    rows
}

/// What an approval is, in words (`Merge`, `Task to review`).
#[must_use]
pub(crate) fn label(kind: &str) -> &'static str {
    approval_label(kind)
}

fn text(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// The `approval.decide` that `act` sends for `row` with the note typed so far, or why it
/// can't be sent (the type doesn't take that decision, or it needs a note first).
///
/// # Errors
///
/// The reason, for a toast.
pub(crate) fn decision(row: &ApprovalRow, act: Act, note: &str) -> Result<DecideParams, String> {
    let note = text(note);
    let params = |decision: &str, answer: Option<String>, note: Option<String>| DecideParams {
        approval: row.id.clone(),
        decision: decision.to_owned(),
        answer,
        note,
    };
    let what = label(&row.approval_type).to_lowercase();
    match (row.approval_type.as_str(), act) {
        ("work" | "merge" | "task" | "plan" | "problem", Act::Approve) => {
            Ok(params("approve", None, note))
        }
        ("work" | "merge" | "task" | "plan" | "problem", Act::Changes) => match note {
            Some(n) => Ok(params("request_changes", None, Some(n))),
            None => Err("Write what should change first".into()),
        },
        ("work" | "merge" | "task" | "problem", Act::Reject) => Ok(params("reject", None, note)),
        ("permission", Act::Approve) => Ok(params("approve", None, note)),
        ("permission", Act::Reject) => Ok(params("reject", None, note)),
        ("clarification", Act::Approve) => match note {
            Some(n) => Ok(params("answer", Some(n), None)),
            None => Err("Type an answer or pick an option first".into()),
        },
        ("blocker", Act::Approve) => match note {
            Some(n) => Ok(params("answer", Some(n), None)),
            None => Err("Type your guidance first, or acknowledge it".into()),
        },
        ("blocker", Act::Changes) => Ok(params("acknowledge", None, None)),
        (_, Act::Changes) => Err(format!("A {what} has no changes to ask for")),
        (_, Act::Reject) => Err(format!("A {what} can't be rejected")),
        (_, Act::Approve) => Err(format!("A {what} can't be decided here")),
    }
}

/// Whether `act` on an approval of type `kind` needs words of yours, which go in its note.
#[must_use]
pub(crate) fn takes_note(kind: &str, act: Act) -> bool {
    match act {
        Act::Approve => matches!(kind, "clarification" | "blocker"),
        Act::Changes => matches!(kind, "work" | "merge" | "task" | "plan" | "problem"),
        Act::Reject => false,
    }
}

/// The text of option `n` (from 1) puts in, for a question or blocker with choices.
#[must_use]
pub(crate) fn option(row: &ApprovalRow, n: usize) -> Option<String> {
    n.checked_sub(1).and_then(|i| row.options.get(i)).cloned()
}

/// What a decision did, as one line for a toast (`SHOP-42 · Merge approved`).
#[must_use]
pub(crate) fn decided_text(row: &ApprovalRow) -> String {
    let what = match (row.approval_type.as_str(), row.status.as_str()) {
        ("permission", "approved") => "Allowed once",
        ("permission", "rejected") => "Denied",
        ("merge", "approved") => "Merge approved",
        ("plan", "approved") => "Plan approved",
        ("problem", "approved") => "Trying again",
        ("problem", "changes_requested") => "Sent back with your note",
        ("problem", "rejected") => "Cancelled",
        ("task", "approved") => "Starts when an agent is free",
        ("task", "changes_requested") => "The Writer has your note",
        (_, "approved") => "Approved",
        (_, "changes_requested") => "Changes requested",
        (_, "rejected") => "Rejected",
        (_, "answered") => "Answer sent",
        (_, "acknowledged") => "Acknowledged",
        (_, other) => other,
    };
    match &row.task {
        Some(task) => format!("{task} · {what}"),
        None => what.to_owned(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn row(id: &str, kind: &str, at: i64) -> ApprovalRow {
        ApprovalRow {
            id: id.into(),
            project_id: "p1".into(),
            task: Some("SHOP-1".into()),
            approval_type: kind.into(),
            status: "pending".into(),
            title: format!("{kind} {id}"),
            body: None,
            options: Vec::new(),
            session: Some("nova@SHOP-1".into()),
            answer: None,
            decision_note: None,
            created_at: at,
            notified_at: None,
            decided_at: None,
            task_title: None,
            merges: Vec::new(),
            criteria: None,
        }
    }

    fn sent(r: &ApprovalRow, act: Act, note: &str) -> (String, Option<String>, Option<String>) {
        let p = decision(r, act, note).unwrap();
        assert_eq!(p.approval, r.id);
        (p.decision, p.answer, p.note)
    }

    #[test]
    fn pending_rows_of_every_project_oldest_first() {
        let mut other = row("o", "merge", 1);
        other.project_id = "p2".into();
        let mut done = row("d", "merge", 2);
        done.status = "approved".into();
        let list = vec![row("b", "work", 30), row("a", "merge", 10), other, done];
        let ids: Vec<_> = rows(&list).iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["o", "a", "b"]);
    }

    #[test]
    fn each_type_takes_its_decisions() {
        let merge = row("1", "merge", 1);
        assert_eq!(
            sent(&merge, Act::Approve, ""),
            ("approve".into(), None, None)
        );
        assert!(decision(&merge, Act::Changes, "  ").is_err());
        assert_eq!(
            sent(&merge, Act::Changes, " split it "),
            ("request_changes".into(), None, Some("split it".into()))
        );
        assert_eq!(sent(&merge, Act::Reject, ""), ("reject".into(), None, None));

        for kind in ["task", "problem"] {
            let r = row("t", kind, 1);
            assert_eq!(sent(&r, Act::Approve, "").0, "approve", "{kind}");
            assert_eq!(sent(&r, Act::Reject, "").0, "reject", "{kind}");
            assert!(decision(&r, Act::Changes, "").is_err(), "{kind}");
            assert_eq!(
                sent(&r, Act::Changes, "again, smaller"),
                (
                    "request_changes".into(),
                    None,
                    Some("again, smaller".into())
                )
            );
        }
        let plan = row("p", "plan", 1);
        assert_eq!(sent(&plan, Act::Approve, "").0, "approve");
        assert!(
            decision(&plan, Act::Reject, "").is_err(),
            "a plan is changed, not rejected"
        );

        let work = row("2", "work", 1);
        assert_eq!(
            sent(&work, Act::Approve, "ship"),
            ("approve".into(), None, Some("ship".into()))
        );

        let perm = row("3", "permission", 1);
        assert_eq!(
            sent(&perm, Act::Approve, ""),
            ("approve".into(), None, None)
        );
        assert_eq!(sent(&perm, Act::Reject, ""), ("reject".into(), None, None));
        assert!(decision(&perm, Act::Changes, "x").is_err());

        let clar = row("4", "clarification", 1);
        assert!(decision(&clar, Act::Approve, "").is_err());
        assert_eq!(
            sent(&clar, Act::Approve, "CSV"),
            ("answer".into(), Some("CSV".into()), None)
        );
        assert!(decision(&clar, Act::Reject, "").is_err());

        let blocker = row("5", "blocker", 1);
        assert!(decision(&blocker, Act::Approve, "").is_err());
        assert_eq!(
            sent(&blocker, Act::Approve, "use the vault"),
            ("answer".into(), Some("use the vault".into()), None)
        );
        assert_eq!(
            sent(&blocker, Act::Changes, ""),
            ("acknowledge".into(), None, None)
        );
    }

    #[test]
    fn options_buttons_and_toasts() {
        let mut clar = row("4", "clarification", 1);
        clar.options = vec!["CSV".into(), "JSON".into()];
        assert_eq!(option(&clar, 2).as_deref(), Some("JSON"));
        assert_eq!(option(&clar, 0), None);
        assert_eq!(option(&clar, 3), None);
        assert_eq!(buttons("clarification").reject, None);
        assert_eq!(buttons("work").secondary, Some("Ask for changes"));
        assert_eq!(label("work"), "Stage");
        let mut done = row("1", "merge", 1);
        done.status = "approved".into();
        assert_eq!(decided_text(&done), "SHOP-1 · Merge approved");
        done.approval_type = "permission".into();
        done.status = "rejected".into();
        done.task = None;
        assert_eq!(decided_text(&done), "Denied");
    }
}
