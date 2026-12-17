//! The rules every work mode row follows, shared by the daemon's `work_mode.*` commands.

use serde_json::Value;
use tako_core::status::{SettingScope, StringEnum as _, WorkItemKind};
use tako_db::repo::work_mode::WorkMode;

use crate::{ConfigError, schema};

fn invalid(at: &str, field: &str, problem: impl Into<String>) -> ConfigError {
    ConfigError::Invalid {
        at: format!("{at}: {field}"),
        problem: problem.into(),
    }
}

/// Checks a work mode: a code made of lower-case letters, digits and `_`, a name, a list of
/// work item kinds for the order, and known check kinds.
///
/// # Errors
///
/// [`ConfigError::Invalid`] naming the field.
pub fn check(m: &WorkMode) -> Result<(), ConfigError> {
    let at = format!("work_mode {}", m.code);
    let code_ok = m.code.starts_with(|c: char| c.is_ascii_lowercase())
        && m.code.len() <= 32
        && m.code
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !code_ok {
        return Err(invalid(
            &at,
            "code",
            "must be a lower-case letter then lower-case letters, digits or _ (at most 32)",
        ));
    }
    if m.name.trim().is_empty() {
        return Err(invalid(&at, "name", "can't be empty"));
    }
    if let Some(order) = &m.work_item_order_json {
        let v: Value = serde_json::from_str(order)
            .map_err(|e| invalid(&at, "work_item_order", e.to_string()))?;
        let kinds = v
            .as_array()
            .ok_or_else(|| invalid(&at, "work_item_order", "must be a list of kinds"))?;
        for k in kinds {
            let k = k.as_str().unwrap_or_default();
            if k.parse::<WorkItemKind>().is_err() {
                return Err(invalid(
                    &at,
                    "work_item_order",
                    format!("must hold {}, got {k:?}", WorkItemKind::VALUES.join(", ")),
                ));
            }
        }
    }
    if let Some(checks) = &m.required_checks_json {
        let v: Value = serde_json::from_str(checks)
            .map_err(|e| invalid(&at, "required_checks", e.to_string()))?;
        schema::validate("automation.required_checks", SettingScope::Project, &v)
            .map_err(|e| invalid(&at, "required_checks", e.to_string()))?;
    }
    crate::template::check(&m.instructions)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn mode() -> WorkMode {
        WorkMode {
            project_id: None,
            code: "strict".into(),
            name: "Strict".into(),
            description: None,
            instructions: "Work on {{task.key}}.".into(),
            work_item_order_json: Some(r#"["test","implement"]"#.into()),
            plan_approval: None,
            required_checks_json: Some(r#"["test","lint"]"#.into()),
            allow_code_changes: true,
            definition_of_done: None,
            is_builtin: false,
            archived_at: None,
        }
    }

    #[test]
    fn a_good_mode_passes_and_each_bad_field_is_named() {
        check(&mode()).unwrap();
        for (change, field) in [
            (
                Box::new(|m: &mut WorkMode| m.code = "Bad Code".into()) as Box<dyn Fn(&mut _)>,
                "code",
            ),
            (Box::new(|m: &mut WorkMode| m.name = " ".into()), "name"),
            (
                Box::new(|m: &mut WorkMode| m.work_item_order_json = Some(r#"["nap"]"#.into())),
                "work_item_order",
            ),
            (
                Box::new(|m: &mut WorkMode| m.required_checks_json = Some(r#"["vibes"]"#.into())),
                "required_checks",
            ),
        ] {
            let mut m = mode();
            change(&mut m);
            let e = check(&m).unwrap_err().to_string();
            assert!(e.contains(field), "{e}");
        }
        let mut m = mode();
        m.instructions = "{{nope}}".into();
        assert!(check(&m).is_err());
    }
}
