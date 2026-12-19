//! Task types: the configurable registry that replaces hard-coded work modes (plan step 9.2).
//!
//! A task type names a kind of work (Feature, Bug Fix...) with its look (icon, colour), its
//! default workflow template, optional required workspaces and custom fields. Custom fields use
//! a small schema ([`FieldDef`]) the app turns into form rows and [`TaskType::check_fields`]
//! validates. [`BUILTIN`] lists the 10 types the migration seeds.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The kind of value a custom field holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    /// Free text.
    Text,
    /// A number.
    Number,
    /// Yes or no.
    Bool,
    /// One of `allowed`.
    Choice,
}

/// One custom field on a task type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDef {
    /// Key in the task's field values: lowercase letters, digits and `_`.
    pub name: String,
    /// The form label.
    pub label: String,
    /// What it holds.
    pub kind: FieldKind,
    /// Must be filled before the task can leave Backlog.
    #[serde(default)]
    pub required: bool,
    /// The values a choice field accepts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<String>,
}

/// A task type, as `task_type` stores it (code unique per scope).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskType {
    /// Stable code: lowercase letters, digits and `_`.
    pub code: String,
    /// What the type picker shows.
    pub name: String,
    /// One line on what it is for (intake reads it).
    pub description: String,
    /// Icon name the app maps to a Nerd Font glyph (with a plain-text fallback).
    pub icon: String,
    /// `#RRGGBB`.
    pub color: String,
    /// The workflow template code it starts from.
    pub default_workflow: String,
    /// Workspace names every task of this type must include.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_workspaces: Vec<String>,
    /// Custom fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldDef>,
}

/// A problem in a task type or in a task's field values.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TaskTypeError {
    /// The code is empty or has other characters than lowercase letters, digits and `_`.
    #[error("{0:?} is not a valid task type code")]
    BadCode(String),
    /// The name is empty.
    #[error("task type {0:?} needs a name")]
    EmptyName(String),
    /// The colour is not `#RRGGBB`.
    #[error("task type {code:?} colour {color:?} is not #RRGGBB")]
    BadColor {
        /// The type.
        code: String,
        /// The colour text.
        color: String,
    },
    /// No default workflow.
    #[error("task type {0:?} needs a default workflow")]
    NoWorkflow(String),
    /// A field name is invalid or used twice.
    #[error("field {0:?} has a bad or repeated name")]
    BadFieldName(String),
    /// A choice field has no allowed values, or another kind has some.
    #[error("field {0:?}: only choice fields list allowed values, and they need at least one")]
    BadChoices(String),
    /// A required field has no value.
    #[error("{0} is required")]
    MissingField(String),
    /// A value has the wrong kind or is not allowed.
    #[error("{field} must be {expected}")]
    BadValue {
        /// The field label.
        field: String,
        /// What it must be.
        expected: String,
    },
    /// A value names a field the type does not have.
    #[error("{0:?} is not a field of this task type")]
    UnknownField(String),
}

fn is_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= 40
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_color(color: &str) -> bool {
    color.len() == 7
        && color.starts_with('#')
        && color.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
}

impl TaskType {
    /// Every problem in the type's definition; empty when it is valid.
    #[must_use]
    pub fn problems(&self) -> Vec<TaskTypeError> {
        let mut errors = Vec::new();
        if !is_code(&self.code) {
            errors.push(TaskTypeError::BadCode(self.code.clone()));
        }
        if self.name.trim().is_empty() {
            errors.push(TaskTypeError::EmptyName(self.code.clone()));
        }
        if !is_color(&self.color) {
            errors.push(TaskTypeError::BadColor {
                code: self.code.clone(),
                color: self.color.clone(),
            });
        }
        if self.default_workflow.trim().is_empty() {
            errors.push(TaskTypeError::NoWorkflow(self.code.clone()));
        }
        let mut names = BTreeSet::new();
        for field in &self.fields {
            if !is_code(&field.name) || !names.insert(field.name.as_str()) {
                errors.push(TaskTypeError::BadFieldName(field.name.clone()));
            }
            let is_choice = field.kind == FieldKind::Choice;
            if is_choice == field.allowed.is_empty() {
                errors.push(TaskTypeError::BadChoices(field.name.clone()));
            }
        }
        errors
    }

    /// Checks the type.
    ///
    /// # Errors
    ///
    /// The first problem [`TaskType::problems`] finds.
    pub fn validate(&self) -> Result<(), TaskTypeError> {
        self.problems().into_iter().next().map_or(Ok(()), Err)
    }

    /// Checks a task's field values (a JSON object) against the type's fields.
    ///
    /// # Errors
    ///
    /// The first missing, unknown or badly typed value.
    pub fn check_fields(
        &self,
        values: &serde_json::Map<String, Value>,
    ) -> Result<(), TaskTypeError> {
        for key in values.keys() {
            if !self.fields.iter().any(|f| &f.name == key) {
                return Err(TaskTypeError::UnknownField(key.clone()));
            }
        }
        for field in &self.fields {
            let value = values.get(&field.name).filter(|v| !v.is_null());
            let Some(value) = value else {
                if field.required {
                    return Err(TaskTypeError::MissingField(field.label.clone()));
                }
                continue;
            };
            let ok = match field.kind {
                FieldKind::Text => value
                    .as_str()
                    .is_some_and(|s| !field.required || !s.trim().is_empty()),
                FieldKind::Number => value.is_number(),
                FieldKind::Bool => value.is_boolean(),
                FieldKind::Choice => value
                    .as_str()
                    .is_some_and(|s| field.allowed.iter().any(|a| a == s)),
            };
            if !ok {
                let expected = match field.kind {
                    FieldKind::Text => "text".to_owned(),
                    FieldKind::Number => "a number".to_owned(),
                    FieldKind::Bool => "yes or no".to_owned(),
                    FieldKind::Choice => format!("one of {}", field.allowed.join(", ")),
                };
                return Err(TaskTypeError::BadValue {
                    field: field.label.clone(),
                    expected,
                });
            }
        }
        Ok(())
    }
}

/// A built-in type as plain data, so it can live in a `const`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Builtin {
    /// Code.
    pub code: &'static str,
    /// Name.
    pub name: &'static str,
    /// Description.
    pub description: &'static str,
    /// Icon name.
    pub icon: &'static str,
    /// `#RRGGBB`.
    pub color: &'static str,
    /// Default workflow template code.
    pub workflow: &'static str,
}

impl Builtin {
    /// The type as an owned [`TaskType`].
    #[must_use]
    pub fn to_task_type(&self) -> TaskType {
        TaskType {
            code: self.code.to_owned(),
            name: self.name.to_owned(),
            description: self.description.to_owned(),
            icon: self.icon.to_owned(),
            color: self.color.to_owned(),
            default_workflow: self.workflow.to_owned(),
            required_workspaces: Vec::new(),
            fields: Vec::new(),
        }
    }
}

/// The 10 built-in task types, in the spec's order.
pub const BUILTIN: &[Builtin] = &[
    Builtin {
        code: "feature",
        name: "Feature",
        description: "New behaviour or a new screen",
        icon: "sparkles",
        color: "#3fcad8",
        workflow: "standard",
    },
    Builtin {
        code: "bug_fix",
        name: "Bug Fix",
        description: "Something works wrongly and needs fixing",
        icon: "bug",
        color: "#ff6b6b",
        workflow: "bug_fix",
    },
    Builtin {
        code: "debug",
        name: "Debug",
        description: "Find out why something happens",
        icon: "search",
        color: "#ffb454",
        workflow: "debug",
    },
    Builtin {
        code: "refactor",
        name: "Refactor",
        description: "Change structure without changing behaviour",
        icon: "wrench",
        color: "#c892ff",
        workflow: "refactor",
    },
    Builtin {
        code: "hotfix",
        name: "Hotfix",
        description: "Urgent fix for a live problem",
        icon: "flame",
        color: "#ff4f81",
        workflow: "quick",
    },
    Builtin {
        code: "code_review",
        name: "Code Review",
        description: "Review a pull request or change",
        icon: "eye",
        color: "#7aa2f7",
        workflow: "pr_review",
    },
    Builtin {
        code: "documentation",
        name: "Documentation",
        description: "Write or update docs",
        icon: "book",
        color: "#9ece6a",
        workflow: "quick",
    },
    Builtin {
        code: "test",
        name: "Test",
        description: "Add or improve tests",
        icon: "flask",
        color: "#e0af68",
        workflow: "tdd",
    },
    Builtin {
        code: "chore",
        name: "Chore",
        description: "Upkeep: dependencies, config, cleanup",
        icon: "broom",
        color: "#8f9bb3",
        workflow: "quick",
    },
    Builtin {
        code: "research",
        name: "Research",
        description: "Look into options and write down findings, no code changes",
        icon: "lightbulb",
        color: "#f7d154",
        workflow: "quick",
    },
];

/// The task type and workflow template an old work mode maps to (migration backfill): work
/// modes mixed the kind of work with how to run it, so each gives both.
#[must_use]
pub fn from_work_mode(code: &str) -> (&'static str, &'static str) {
    match code {
        "tdd" => ("feature", "tdd"),
        "ask" => ("research", "quick"),
        "review" => ("code_review", "pr_review"),
        "hotfix" => ("hotfix", "quick"),
        // standard, plan_first and custom modes.
        _ => ("feature", "standard"),
    }
}

/// The built-in type with `code`.
#[must_use]
pub fn builtin(code: &str) -> Option<&'static Builtin> {
    BUILTIN.iter().find(|b| b.code == code)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;
    use crate::workflow::templates;

    #[test]
    fn builtins_are_valid_and_name_real_templates() {
        assert_eq!(BUILTIN.len(), 10);
        let mut codes = BTreeSet::new();
        for b in BUILTIN {
            assert!(codes.insert(b.code), "{} twice", b.code);
            assert_eq!(b.to_task_type().problems(), [], "{}", b.code);
            assert!(templates::by_code(b.workflow).is_some(), "{}", b.code);
        }
    }

    #[test]
    fn work_modes_map_to_real_types_and_templates() {
        for mode in [
            "standard",
            "tdd",
            "plan_first",
            "ask",
            "review",
            "hotfix",
            "mine",
        ] {
            let (ty, workflow) = from_work_mode(mode);
            assert!(builtin(ty).is_some(), "{mode}");
            assert!(templates::by_code(workflow).is_some(), "{mode}");
        }
        assert_eq!(from_work_mode("review"), ("code_review", "pr_review"));
    }

    #[test]
    fn bad_definitions_give_named_errors() {
        let mut t = builtin("feature").unwrap().to_task_type();
        t.code = "Feature!".into();
        t.color = "teal".into();
        t.name = " ".into();
        t.default_workflow = String::new();
        t.fields = vec![
            FieldDef {
                name: "area".into(),
                label: "Area".into(),
                kind: FieldKind::Choice,
                required: false,
                allowed: vec![],
            },
            FieldDef {
                name: "area".into(),
                label: "Area again".into(),
                kind: FieldKind::Text,
                required: false,
                allowed: vec!["x".into()],
            },
        ];
        assert_eq!(
            t.problems(),
            [
                TaskTypeError::BadCode("Feature!".into()),
                TaskTypeError::EmptyName("Feature!".into()),
                TaskTypeError::BadColor {
                    code: "Feature!".into(),
                    color: "teal".into()
                },
                TaskTypeError::NoWorkflow("Feature!".into()),
                TaskTypeError::BadChoices("area".into()),
                TaskTypeError::BadFieldName("area".into()),
                TaskTypeError::BadChoices("area".into()),
            ]
        );
    }

    #[test]
    fn field_values_are_checked() {
        let mut t = builtin("bug_fix").unwrap().to_task_type();
        t.fields = vec![
            FieldDef {
                name: "severity".into(),
                label: "Severity".into(),
                kind: FieldKind::Choice,
                required: true,
                allowed: vec!["low".into(), "high".into()],
            },
            FieldDef {
                name: "customers".into(),
                label: "Customers hit".into(),
                kind: FieldKind::Number,
                required: false,
                allowed: vec![],
            },
        ];
        t.validate().unwrap();
        let map = |v: Value| v.as_object().unwrap().clone();
        assert!(t.check_fields(&map(json!({"severity": "high"}))).is_ok());
        assert_eq!(
            t.check_fields(&map(json!({}))),
            Err(TaskTypeError::MissingField("Severity".into()))
        );
        assert_eq!(
            t.check_fields(&map(json!({"severity": "mid"})))
                .unwrap_err()
                .to_string(),
            "Severity must be one of low, high"
        );
        assert_eq!(
            t.check_fields(&map(json!({"severity": "low", "customers": "many"}))),
            Err(TaskTypeError::BadValue {
                field: "Customers hit".into(),
                expected: "a number".into()
            })
        );
        assert_eq!(
            t.check_fields(&map(json!({"severity": "low", "eta": 3}))),
            Err(TaskTypeError::UnknownField("eta".into()))
        );
    }

    #[test]
    fn json_round_trips() {
        let t = builtin("test").unwrap().to_task_type();
        let back: TaskType = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(back, t);
    }
}
