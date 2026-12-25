//! Roles and stage types, as the Workflows pane lists them and as its form changes them.
//!
//! Built-in ones are read only: Duplicate starts one of your own from them. A role or stage
//! type of yours has a name, a code that never changes (workflow graphs store it), and what an
//! agent is told about it.

use serde_json::{Map, Value, json};
use tako_core::RoleCode;
use tako_core::workflow::StageType;
use tako_core::workflow::handoff::Output;
use tako_proto::setup::{CreateParams, IdParams, UpdateParams};

use crate::connection::SetupCall;
use crate::store::Setup;

/// Which list a row is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    /// A role.
    Role,
    /// A stage type.
    StageType,
}

impl What {
    /// What one is called, in a sentence.
    pub(crate) const fn noun(self) -> &'static str {
        match self {
            Self::Role => "role",
            Self::StageType => "stage type",
        }
    }
}

/// A role or a stage type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// Which it is.
    pub(crate) what: What,
    /// Its row id; empty for a stage type built into Tako, which has no row.
    pub(crate) id: String,
    /// What workflows store.
    pub(crate) code: String,
    /// What lists show.
    pub(crate) name: String,
    /// A role's description, or what an agent on a stage of the type is told to do.
    pub(crate) about: String,
    /// The fields a stage of the type passes on, one a line (see [`passes_text`]).
    pub(crate) passes: String,
    /// Tako's own: read only.
    pub(crate) builtin: bool,
    /// Archived.
    pub(crate) archived: bool,
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_owned()
}

fn flag(v: &Value, key: &str) -> bool {
    matches!(v.get(key), Some(Value::Bool(true))) || v.get(key).and_then(Value::as_i64) == Some(1)
}

fn live(v: &Value) -> bool {
    v.get("archived_at").is_none_or(Value::is_null)
}

/// The roles in their order, built-in ones first; archived ones only when asked for.
pub(crate) fn roles(setup: &Setup, archived: bool) -> Vec<Item> {
    let mut rows: Vec<&Value> = setup.roles.iter().filter(|r| archived || live(r)).collect();
    rows.sort_by_key(|r| {
        (
            !flag(r, "is_builtin"),
            r.get("sort").and_then(Value::as_i64).unwrap_or(0),
            text(r, "name"),
        )
    });
    rows.into_iter()
        .map(|r| Item {
            what: What::Role,
            id: text(r, "id"),
            code: text(r, "code"),
            name: text(r, "name"),
            about: text(r, "description"),
            passes: String::new(),
            builtin: flag(r, "is_builtin"),
            archived: !live(r),
        })
        .collect()
}

/// The stage types: Tako's own, then yours by name; archived ones only when asked for.
pub(crate) fn stage_types(setup: &Setup, archived: bool) -> Vec<Item> {
    let built = StageType::ALL
        .iter()
        .filter(|k| **k != StageType::Custom)
        .map(|k| Item {
            what: What::StageType,
            id: String::new(),
            code: k.as_str().to_owned(),
            name: k.title().to_owned(),
            about: String::new(),
            passes: String::new(),
            builtin: true,
            archived: false,
        });
    let mut yours: Vec<Item> = setup
        .stage_types
        .iter()
        .filter(|r| archived || live(r))
        .map(|r| Item {
            what: What::StageType,
            id: text(r, "id"),
            code: text(r, "code"),
            name: text(r, "name"),
            about: text(r, "guidance"),
            passes: passes_text(r.get("passes_json").unwrap_or(&Value::Null)),
            builtin: false,
            archived: !live(r),
        })
        .collect();
    yours.sort_by(|a, b| a.name.cmp(&b.name));
    built.chain(yours).collect()
}

/// The passed fields as the form shows them: one a line, `key: what to write in it`, with a
/// `!` after the key of a field the stage can't pass without.
pub(crate) fn passes_text(stored: &Value) -> String {
    let list: Vec<Output> = match stored {
        Value::String(s) => serde_json::from_str(s).unwrap_or_default(),
        other => serde_json::from_value(other.clone()).unwrap_or_default(),
    };
    list.iter()
        .map(|o| {
            let must = if o.required { "!" } else { "" };
            format!("{}{must}: {}", o.key, o.about)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The passed fields typed as [`passes_text`] shows them.
pub(crate) fn parse_passes(typed: &str) -> Result<Vec<Output>, String> {
    typed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|line| {
            let (key, about) = line.split_once(':').unwrap_or((line, ""));
            let key = key.trim();
            let (key, required) = match key.strip_suffix('!') {
                Some(k) => (k.trim_end(), true),
                None => (key, false),
            };
            if key.is_empty() || key.contains(char::is_whitespace) {
                return Err(format!(
                    "write each passed field as key: what to write in it, got {line:?}"
                ));
            }
            Ok(Output {
                key: key.to_owned(),
                about: about.trim().to_owned(),
                required,
            })
        })
        .collect()
}

/// A code made from a name: lower-case letters, digits and `_`, starting with a letter.
pub(crate) fn code_from(name: &str) -> String {
    let mut out = String::new();
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    let out = out.trim_end_matches('_');
    let out = out.trim_start_matches(|c: char| !c.is_ascii_lowercase());
    out.chars().take(32).collect()
}

/// A field of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// The name.
    Name,
    /// The code (new ones only).
    Code,
    /// A role's description, or a stage type's guidance.
    About,
    /// A stage type's passed fields.
    Passes,
}

impl Field {
    /// Takes several lines.
    pub(crate) const fn multiline(self) -> bool {
        matches!(self, Self::About | Self::Passes)
    }
}

/// The form of a new or changed role or stage type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemForm {
    /// What it makes.
    pub(crate) what: What,
    /// The row it changes; `None` makes a new one.
    pub(crate) id: Option<String>,
    /// The fields and their text, in order.
    pub(crate) fields: Vec<(Field, String)>,
    /// What they held when the form opened.
    pub(crate) was: Vec<(Field, String)>,
    /// The focused field.
    pub(crate) focus: usize,
    /// Why it was refused.
    pub(crate) error: Option<String>,
    /// Sent; waiting for takod.
    pub(crate) sending: bool,
}

impl ItemForm {
    fn with(what: What, id: Option<String>, from: Option<&Item>) -> Self {
        let get = |f: fn(&Item) -> &String| from.map(|i| f(i).clone()).unwrap_or_default();
        let mut fields = vec![(Field::Name, get(|i| &i.name))];
        if id.is_none() {
            fields.push((Field::Code, get(|i| &i.code)));
        }
        fields.push((Field::About, get(|i| &i.about)));
        if what == What::StageType {
            fields.push((Field::Passes, get(|i| &i.passes)));
        }
        Self {
            what,
            id,
            was: fields.clone(),
            fields,
            focus: 0,
            error: None,
            sending: false,
        }
    }

    /// A blank one.
    pub(crate) fn new(what: What) -> Self {
        Self::with(what, None, None)
    }

    /// A new one that starts as a copy of `from`.
    pub(crate) fn copy(from: &Item) -> Self {
        let mut start = from.clone();
        start.name = format!("{} copy", from.name);
        start.code = code_from(&format!("{}_copy", from.code));
        Self::with(from.what, None, Some(&start))
    }

    /// Changing `item`, one of yours.
    pub(crate) fn edit(item: &Item) -> Self {
        Self::with(item.what, Some(item.id.clone()), Some(item))
    }

    /// The form's title.
    pub(crate) fn title(&self) -> String {
        let verb = if self.id.is_some() { "Edit" } else { "New" };
        format!("{verb} {}", self.what.noun())
    }

    /// The focused field.
    pub(crate) fn focused(&self) -> Field {
        self.fields.get(self.focus).map_or(Field::Name, |(f, _)| *f)
    }

    /// The focused field's text.
    pub(crate) fn text_mut(&mut self) -> Option<&mut String> {
        self.fields.get_mut(self.focus).map(|(_, text)| text)
    }

    /// The text of `field`.
    pub(crate) fn get(&self, field: Field) -> &str {
        self.fields
            .iter()
            .find(|(f, _)| *f == field)
            .map_or("", |(_, text)| text.as_str())
    }

    /// The code it will be saved with: the typed one, else one made from the name.
    pub(crate) fn code(&self) -> String {
        let typed = self.get(Field::Code).trim();
        if typed.is_empty() {
            code_from(self.get(Field::Name))
        } else {
            typed.to_owned()
        }
    }

    /// Focuses the next field (`by` 1) or the one before (-1).
    pub(crate) fn step(&mut self, by: isize) {
        self.focus = crate::keys::wrap(self.focus, by, self.fields.len());
    }

    /// The label and the hint of an empty `field`.
    pub(crate) fn label(&self, field: Field) -> (&'static str, &'static str) {
        match (field, self.what) {
            (Field::Name, What::Role) => ("Name", "Security reviewer"),
            (Field::Name, What::StageType) => ("Name", "Spike"),
            (Field::Code, _) => ("Code", "Made from the name"),
            (Field::About, What::Role) => ("Description", "One line on what this role does"),
            (Field::About, What::StageType) => (
                "Guidance",
                "What an agent on a stage of this type is told to do",
            ),
            (Field::Passes, _) => ("Passes on", "how_to_test!: How to check the change"),
        }
    }

    /// Checks the form and turns it into takod's call.
    pub(crate) fn call(&self) -> Result<SetupCall, (Field, String)> {
        let name = self.get(Field::Name).trim();
        if name.is_empty() {
            return Err((Field::Name, "give it a name".into()));
        }
        let mut fields = Map::new();
        fields.insert("name".into(), json!(name));
        let about = self.get(Field::About).trim();
        match self.what {
            What::Role => {
                fields.insert("description".into(), json!(about));
            }
            What::StageType => {
                fields.insert("guidance".into(), json!(about));
                let passes =
                    parse_passes(self.get(Field::Passes)).map_err(|e| (Field::Passes, e))?;
                fields.insert("passes_json".into(), json!(passes));
            }
        }
        if let Some(id) = &self.id {
            let p = UpdateParams {
                id: id.clone(),
                fields,
            };
            return Ok(match self.what {
                What::Role => SetupCall::UpdateRole(p),
                What::StageType => SetupCall::UpdateStageType(p),
            });
        }
        let code = self.code();
        if code.parse::<RoleCode>().is_err() {
            return Err((
                Field::Code,
                "a lower-case letter, then up to 31 lower-case letters, digits, - or _".into(),
            ));
        }
        fields.insert("code".into(), json!(code));
        let p = CreateParams { fields };
        Ok(match self.what {
            What::Role => SetupCall::CreateRole(p),
            What::StageType => SetupCall::CreateStageType(p),
        })
    }
}

/// takod's call that archives `item`.
pub(crate) fn archive_call(item: &Item) -> SetupCall {
    let p = IdParams {
        id: item.id.clone(),
    };
    match item.what {
        What::Role => SetupCall::ArchiveRole(p),
        What::StageType => SetupCall::ArchiveStageType(p),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn setup() -> Setup {
        Setup {
            roles: vec![
                json!({"id": "r9", "code": "security", "name": "Security", "description": "Reads for holes", "is_builtin": 0, "sort": 0, "archived_at": null}),
                json!({"id": "r1", "code": "lead", "name": "Lead", "description": "Goes first", "is_builtin": 1, "sort": 1, "archived_at": null}),
                json!({"id": "r2", "code": "old", "name": "Old", "is_builtin": 0, "sort": 0, "archived_at": 5}),
            ],
            stage_types: vec![json!({
                "id": "t1", "code": "spike", "name": "Spike", "guidance": "Try it quickly",
                "passes_json": "[{\"key\":\"finding\",\"about\":\"What you learned\",\"required\":true}]",
                "archived_at": null
            })],
            ..Setup::default()
        }
    }

    #[test]
    fn built_in_rows_come_first_and_archived_ones_stay_out() {
        let s = setup();
        let r = roles(&s, false);
        assert_eq!(
            r.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
            ["Lead", "Security"]
        );
        assert!(r[0].builtin && !r[1].builtin);
        assert!(
            roles(&s, true)
                .iter()
                .any(|i| i.name == "Old" && i.archived)
        );
        let t = stage_types(&s, false);
        assert!(t[0].builtin && t[0].id.is_empty());
        let spike = t.last().unwrap();
        assert_eq!(
            (spike.name.as_str(), spike.passes.as_str()),
            ("Spike", "finding!: What you learned")
        );
        assert!(!t.iter().any(|i| i.code == "custom"));
    }

    #[test]
    fn passed_fields_read_back_as_typed() {
        let typed = "finding!: What you learned\nlinks : Where to look\n\nnotes";
        let list = parse_passes(typed).unwrap();
        assert_eq!(list.len(), 3);
        assert!(list[0].required && !list[1].required);
        assert_eq!(
            (list[1].key.as_str(), list[1].about.as_str()),
            ("links", "Where to look")
        );
        assert_eq!(list[2].about, "");
        assert_eq!(
            passes_text(&json!(list)),
            "finding!: What you learned\nlinks: Where to look\nnotes: "
        );
        assert!(parse_passes("two words: no").is_err());
    }

    #[test]
    fn a_code_is_made_from_the_name() {
        assert_eq!(code_from("Security reviewer"), "security_reviewer");
        assert_eq!(code_from("  2nd Pass! "), "nd_pass");
        assert_eq!(code_from("Über"), "ber");
    }

    #[test]
    fn a_new_role_is_created_with_a_code_from_its_name() {
        let mut f = ItemForm::new(What::Role);
        assert_eq!(f.call().unwrap_err().0, Field::Name);
        f.fields[0].1 = "Security reviewer".into();
        f.fields[2].1 = "Reads for holes".into();
        let SetupCall::CreateRole(p) = f.call().unwrap() else {
            panic!("not a create");
        };
        assert_eq!(p.fields["code"], "security_reviewer");
        assert_eq!(p.fields["description"], "Reads for holes");
        f.fields[1].1 = "Bad Code".into();
        assert_eq!(f.call().unwrap_err().0, Field::Code);
    }

    #[test]
    fn a_copy_and_an_edit_of_a_stage_type() {
        let s = setup();
        let types = stage_types(&s, false);
        let spike = types.last().unwrap();
        let copy = ItemForm::copy(spike);
        assert_eq!(copy.title(), "New stage type");
        assert_eq!(copy.get(Field::Name), "Spike copy");
        assert_eq!(copy.code(), "spike_copy");
        let SetupCall::CreateStageType(p) = copy.call().unwrap() else {
            panic!("not a create");
        };
        assert_eq!(p.fields["passes_json"][0]["key"], "finding");

        let mut edit = ItemForm::edit(spike);
        assert!(!edit.fields.iter().any(|(f, _)| *f == Field::Code));
        edit.fields[1].1 = "Try it in an hour".into();
        let SetupCall::UpdateStageType(p) = edit.call().unwrap() else {
            panic!("not an update");
        };
        assert_eq!(
            (p.id.as_str(), &p.fields["guidance"]),
            ("t1", &json!("Try it in an hour"))
        );
        assert!(!p.fields.contains_key("code"));
        assert_eq!(
            archive_call(spike),
            SetupCall::ArchiveStageType(IdParams { id: "t1".into() })
        );
    }
}
