//! A written task as you review it before it starts, built from takod's `task.intake`: every
//! value with where it came from. Pure, so it is tested without a window.

use std::collections::BTreeMap;

use serde_json::Value;
use tako_proto::setup::IntakeView;

use crate::components::origin::Origin;

/// A lifecycle state's title (`ready` is `Ready`).
#[must_use]
pub(crate) fn state_title(state: &str) -> &'static str {
    crate::tasks::model::COLUMNS
        .iter()
        .find(|(id, _)| *id == state)
        .map_or("its next state", |(_, title)| title)
}

/// A value on the review card with where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    /// The value in words.
    pub(crate) value: String,
    /// AI, Override (your edit) or Inherited.
    pub(crate) origin: Origin,
}

/// One workspace on the review card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Workspace {
    /// Short code.
    pub(crate) code: String,
    /// Name.
    pub(crate) name: String,
    /// Why intake picked it.
    pub(crate) reason: Option<String>,
    /// Whether intake picked it (else you did, or it came with the task).
    pub(crate) origin: Origin,
    /// Its workflow, `Standard Development v1`, and where that came from.
    pub(crate) workflow: Field,
    /// Stage agents: role and agent.
    pub(crate) agents: Vec<(String, String)>,
    /// The workspace it waits for.
    pub(crate) depends_on: Option<String>,
    /// Where the dependency came from, when intake or you set it.
    pub(crate) depends_origin: Option<Origin>,
}

/// The review card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Review {
    /// `SHOP-42`.
    pub(crate) key: String,
    /// Title.
    pub(crate) title: String,
    /// What it asks for.
    pub(crate) description: Option<String>,
    /// `From GitHub`.
    pub(crate) source: Option<String>,
    /// Its type.
    pub(crate) task_type: Option<Field>,
    /// Its priority, `P1`.
    pub(crate) priority: Option<Field>,
    /// Acceptance criteria.
    pub(crate) criteria: Vec<String>,
    /// Questions only you can answer.
    pub(crate) questions: Vec<String>,
    /// Tasks it waits for.
    pub(crate) depends_on: Vec<String>,
    /// Intake's confidence, percent.
    pub(crate) confidence: Option<u32>,
    /// Its workspaces.
    pub(crate) workspaces: Vec<Workspace>,
}

/// A JSON value in words: strings bare, lists joined.
fn words(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(words).collect::<Vec<_>>().join(", "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn list(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(words).filter(|s| !s.is_empty()).collect(),
        Value::Null => Vec::new(),
        other => vec![words(other)],
    }
}

/// Builds the review card. The newest decision on a field wins; a human one is an Override.
#[must_use]
pub(crate) fn review(v: &IntakeView) -> Review {
    let mut latest: BTreeMap<(Option<&str>, &str), &tako_proto::setup::IntakeDecisionView> =
        BTreeMap::new();
    let mut agents: BTreeMap<&str, Vec<(String, String)>> = BTreeMap::new();
    for d in &v.decisions {
        if d.field == "agent" {
            let role = d.value.get("role").map(words).unwrap_or_default();
            let agent = d.value.get("agent").map(words).unwrap_or_default();
            let list = agents
                .entry(d.workspace.as_deref().unwrap_or(""))
                .or_default();
            list.retain(|(r, _)| r != &role);
            list.push((role, agent));
            continue;
        }
        let key = (d.workspace.as_deref(), d.field.as_str());
        if d.decided_by == "human" && d.value.is_null() {
            // Your reset: the workflow goes back to the inherited one, anything else back to
            // intake's value.
            if d.field == "workflow" {
                latest.remove(&key);
            } else if let Some(ai) = v.decisions.iter().rev().find(|x| {
                x.decided_by == "agent" && x.field == d.field && x.workspace == d.workspace
            }) {
                latest.insert(key, ai);
            } else {
                latest.remove(&key);
            }
            continue;
        }
        latest.insert(key, d);
    }
    let origin = |d: &tako_proto::setup::IntakeDecisionView| {
        if d.decided_by == "agent" {
            Origin::Ai(d.reason.clone().map(Into::into))
        } else {
            Origin::Override
        }
    };
    let field = |name: &str, show: &dyn Fn(&Value) -> String| {
        latest.get(&(None, name)).map(|d| Field {
            value: show(&d.value),
            origin: origin(d),
        })
    };
    let get = |name: &str| latest.get(&(None, name)).map(|d| &d.value);
    let workspaces = v
        .workspaces
        .iter()
        .map(|w| {
            let picked = latest.get(&(Some(w.code.as_str()), "workspace"));
            let chosen = latest.get(&(Some(w.code.as_str()), "workflow"));
            let level = w.level.clone().unwrap_or_else(|| "global".to_owned());
            let workflow_origin = match (chosen, level.as_str()) {
                (Some(d), _) => origin(d),
                (None, "task") => Origin::Override,
                (None, l) => Origin::Inherited(l.replace('_', " + ").into()),
            };
            Workspace {
                code: w.code.clone(),
                name: w.name.clone(),
                reason: picked.and_then(|d| d.reason.clone()),
                origin: match (picked, w.recommended_by.as_deref()) {
                    (Some(d), _) => origin(d),
                    (None, Some("ai")) => Origin::Ai(None),
                    (None, Some("human")) => Origin::Override,
                    _ => Origin::Inherited("task".into()),
                },
                workflow: Field {
                    value: w
                        .workflow
                        .clone()
                        .unwrap_or_else(|| "No workflow yet".to_owned()),
                    origin: workflow_origin,
                },
                agents: agents.remove(w.code.as_str()).unwrap_or_default(),
                depends_on: w.depends_on.clone(),
                depends_origin: latest
                    .get(&(Some(w.code.as_str()), "depends_on"))
                    .map(|d| origin(d)),
            }
        })
        .collect();
    Review {
        key: v.key.clone(),
        title: v.title.clone(),
        description: v.description.clone().filter(|d| !d.trim().is_empty()),
        source: v.source.clone(),
        task_type: field("type", &|v| words(v)),
        priority: field("priority", &|v| format!("P{}", words(v))),
        criteria: get("acceptance_criteria").map(list).unwrap_or_default(),
        questions: get("open_questions").map(list).unwrap_or_default(),
        depends_on: get("depends_on").map(list).unwrap_or_default(),
        confidence: v
            .decisions
            .iter()
            .rev()
            .find(|d| d.decided_by == "agent")
            .and_then(|d| d.confidence),
        workspaces,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;
    use tako_proto::setup::{IntakeDecisionView, IntakeWorkspace};

    use super::*;

    /// The auth sample as takod answers it after intake.
    pub(crate) fn auth() -> IntakeView {
        let d = |field: &str, ws: Option<&str>, value: Value, reason: Option<&str>, by: &str| {
            IntakeDecisionView {
                field: field.into(),
                workspace: ws.map(Into::into),
                value,
                reason: reason.map(Into::into),
                confidence: (by == "agent").then_some(85),
                decided_by: by.into(),
            }
        };
        IntakeView {
            id: "T1".into(),
            key: "SHOP-1".into(),
            title: "Add login with email and password".into(),
            description: Some("Users sign in with email.".into()),
            lifecycle: "inbox".into(),
            source: Some("GitHub".into()),
            decisions: vec![
                d(
                    "type",
                    None,
                    json!("feature"),
                    Some("A new login flow"),
                    "agent",
                ),
                d("priority", None, json!(1), None, "agent"),
                d(
                    "acceptance_criteria",
                    None,
                    json!(["Sign in works", "Errors show"]),
                    None,
                    "agent",
                ),
                d(
                    "workspace",
                    Some("BE"),
                    json!("BE"),
                    Some("Auth API"),
                    "agent",
                ),
                d(
                    "workspace",
                    Some("FE"),
                    json!("FE"),
                    Some("Login form"),
                    "agent",
                ),
                d(
                    "agent",
                    Some("BE"),
                    json!({"role": "lead", "agent": "nova"}),
                    None,
                    "agent",
                ),
                d(
                    "agent",
                    Some("FE"),
                    json!({"role": "lead", "agent": "nova"}),
                    None,
                    "agent",
                ),
                d(
                    "agent",
                    Some("FE"),
                    json!({"role": "tester", "agent": "rex"}),
                    None,
                    "agent",
                ),
                d("priority", None, json!(0), None, "human"),
            ],
            workspaces: vec![
                IntakeWorkspace {
                    code: "BE".into(),
                    name: "Backend".into(),
                    recommended_by: Some("ai".into()),
                    workflow: Some("Standard Development v1".into()),
                    level: Some("global".into()),
                    depends_on: None,
                },
                IntakeWorkspace {
                    code: "FE".into(),
                    name: "Frontend".into(),
                    recommended_by: Some("ai".into()),
                    workflow: Some("TDD v2".into()),
                    level: Some("task".into()),
                    depends_on: Some("BE".into()),
                },
            ],
            ..IntakeView::default()
        }
    }

    #[test]
    fn the_review_card_shows_where_each_value_came_from() {
        let r = review(&auth());
        let ty = r.task_type.unwrap();
        assert_eq!(ty.value, "feature");
        assert_eq!(ty.origin, Origin::Ai(Some("A new login flow".into())));
        // Your edit after the AI's wins and shows as an Override.
        assert_eq!(
            r.priority.unwrap(),
            Field {
                value: "P0".into(),
                origin: Origin::Override
            }
        );
        assert_eq!(r.criteria, ["Sign in works", "Errors show"]);
        assert_eq!(r.confidence, Some(85));
        let be = &r.workspaces[0];
        assert_eq!(be.reason.as_deref(), Some("Auth API"));
        assert_eq!(be.workflow.origin, Origin::Inherited("global".into()));
        assert_eq!(be.agents, [("lead".to_owned(), "nova".to_owned())]);
        let fe = &r.workspaces[1];
        assert_eq!(fe.workflow.origin, Origin::Override);
        assert_eq!(fe.depends_on.as_deref(), Some("BE"));
        assert_eq!(fe.agents.len(), 2);
        assert!(r.questions.is_empty());
    }

    #[test]
    fn a_reset_goes_back_to_intake_or_to_the_inherited_workflow() {
        let mut v = auth();
        let human = |field: &str, ws: Option<&str>, value: Value| IntakeDecisionView {
            field: field.into(),
            workspace: ws.map(Into::into),
            value,
            decided_by: "human".into(),
            ..IntakeDecisionView::default()
        };
        v.decisions.push(human("priority", None, Value::Null));
        v.decisions
            .push(human("workflow", Some("FE"), json!("TDD")));
        v.decisions.push(human("workflow", Some("FE"), Value::Null));
        v.workspaces[1].level = Some("project_workspace".into());
        let r = review(&v);
        let p = r.priority.unwrap();
        assert_eq!((p.value.as_str(), &p.origin), ("P1", &Origin::Ai(None)));
        assert_eq!(
            r.workspaces[1].workflow.origin,
            Origin::Inherited("project + workspace".into())
        );
    }

    #[test]
    fn states_have_their_columns_name() {
        assert_eq!(state_title("ready"), "Ready");
    }
}
