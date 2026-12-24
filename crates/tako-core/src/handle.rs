//! Task keys and session handles.
//!
//! A task key is a project's key prefix and a number, e.g. `SHOP-42`. A session handle is
//! `code_name@TASK-KEY.workspace`, e.g. `nova@SHOP-42.be`; project-level sessions have no
//! workspace, so their handle is just `nova@SHOP-42`. Parsing is strict, so a parsed value
//! always prints back as the same text.
//!
//! Character rules (not spelled out in the data model; chosen so handles split unambiguously):
//! - code names and workspace short codes: a lower-case letter, then lower-case letters, digits,
//!   `-` or `_`; at most 32 and 16 characters.
//! - key prefixes: an upper-case letter, then upper-case letters or digits; at most 10.
//! - task numbers: 1 or more, no leading zeros, fitting in a `u32`.

use std::fmt;
use std::str::FromStr;

/// The error from parsing a code name, short code, key prefix, task key or handle.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseHandleError {
    /// Not a valid agent code name.
    #[error(
        "invalid code name {0:?}: expected a lower-case letter then up to 31 lower-case letters, digits, '-' or '_'"
    )]
    CodeName(String),
    /// Not a valid role code.
    #[error(
        "invalid role code {0:?}: expected a lower-case letter then up to 31 lower-case letters, digits, '-' or '_'"
    )]
    RoleCode(String),
    /// Not a valid workspace short code.
    #[error(
        "invalid workspace code {0:?}: expected a lower-case letter then up to 15 lower-case letters, digits, '-' or '_'"
    )]
    ShortCode(String),
    /// Not a valid project key prefix.
    #[error(
        "invalid key prefix {0:?}: expected an upper-case letter then up to 9 upper-case letters or digits"
    )]
    KeyPrefix(String),
    /// Not a valid task key.
    #[error("invalid task key {0:?}: expected PREFIX-NUMBER, e.g. SHOP-42")]
    TaskKey(String),
    /// Not a valid handle.
    #[error("invalid handle {0:?}: expected code_name@TASK-KEY or code_name@TASK-KEY.workspace")]
    Handle(String),
}

const CODE_NAME_MAX: usize = 32;
const SHORT_CODE_MAX: usize = 16;
const KEY_PREFIX_MAX: usize = 10;

fn is_lower_code(s: &str, max: usize) -> bool {
    let mut bytes = s.bytes();
    s.len() <= max
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn is_key_prefix(s: &str) -> bool {
    let mut bytes = s.bytes();
    s.len() <= KEY_PREFIX_MAX
        && bytes.next().is_some_and(|b| b.is_ascii_uppercase())
        && bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

macro_rules! checked_string {
    ($(#[$meta:meta])* $name:ident, $check:expr, $error:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// The text form.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = ParseHandleError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                let check: fn(&str) -> bool = $check;
                if check(s) {
                    Ok(Self(s.to_owned()))
                } else {
                    Err(ParseHandleError::$error(s.to_owned()))
                }
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

checked_string!(
    /// An agent's code name, e.g. `nova`. Used in handles and `@nova` mentions.
    CodeName,
    |s| is_lower_code(s, CODE_NAME_MAX),
    CodeName
);

checked_string!(
    /// A role's code, e.g. `developer`: what an agent is, what a stage or group asks for and
    /// what an assignment fills. The `role` table says which codes exist; see [`crate::role`].
    RoleCode,
    |s| is_lower_code(s, CODE_NAME_MAX),
    RoleCode
);

checked_string!(
    /// A workspace's short code, e.g. `be`. Used in handles and `@workspace:be`.
    ShortCode,
    |s| is_lower_code(s, SHORT_CODE_MAX),
    ShortCode
);

checked_string!(
    /// A project's task key prefix, e.g. `SHOP`.
    KeyPrefix,
    is_key_prefix,
    KeyPrefix
);

/// A task's key, e.g. `SHOP-42`: the project's key prefix and the task's number.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskKey {
    prefix: KeyPrefix,
    number: u32,
}

impl TaskKey {
    /// Builds a key, or `None` if `number` is 0.
    #[must_use]
    pub fn new(prefix: KeyPrefix, number: u32) -> Option<Self> {
        (number > 0).then_some(Self { prefix, number })
    }

    /// The project's key prefix, e.g. `SHOP`.
    #[must_use]
    pub fn prefix(&self) -> &KeyPrefix {
        &self.prefix
    }

    /// The task's number within the project, e.g. 42.
    #[must_use]
    pub fn number(&self) -> u32 {
        self.number
    }
}

impl fmt::Display for TaskKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.prefix, self.number)
    }
}

impl FromStr for TaskKey {
    type Err = ParseHandleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || ParseHandleError::TaskKey(s.to_owned());
        let (prefix, number) = s.split_once('-').ok_or_else(bad)?;
        let prefix: KeyPrefix = prefix.parse().map_err(|_| bad())?;
        let canonical_number = !number.is_empty()
            && !number.starts_with('0')
            && number.bytes().all(|b| b.is_ascii_digit());
        if !canonical_number {
            return Err(bad());
        }
        let number: u32 = number.parse().map_err(|_| bad())?;
        Self::new(prefix, number).ok_or_else(bad)
    }
}

/// A session's handle: `code_name@TASK-KEY.workspace`, or `code_name@TASK-KEY` for a
/// project-level session that has no workspace.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Handle {
    agent: CodeName,
    task: TaskKey,
    workspace: Option<ShortCode>,
}

impl Handle {
    /// A handle for a session in one workspace, e.g. `nova@SHOP-42.be`.
    #[must_use]
    pub fn new(agent: CodeName, task: TaskKey, workspace: ShortCode) -> Self {
        Self {
            agent,
            task,
            workspace: Some(workspace),
        }
    }

    /// A handle for a project-level session with no workspace, e.g. `nova@SHOP-42`.
    #[must_use]
    pub fn project_level(agent: CodeName, task: TaskKey) -> Self {
        Self {
            agent,
            task,
            workspace: None,
        }
    }

    /// The agent's code name.
    #[must_use]
    pub fn agent(&self) -> &CodeName {
        &self.agent
    }

    /// The task's key.
    #[must_use]
    pub fn task(&self) -> &TaskKey {
        &self.task
    }

    /// The workspace's short code; `None` for a project-level session.
    #[must_use]
    pub fn workspace(&self) -> Option<&ShortCode> {
        self.workspace.as_ref()
    }
}

impl fmt::Display for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.agent, self.task)?;
        if let Some(workspace) = &self.workspace {
            write!(f, ".{workspace}")?;
        }
        Ok(())
    }
}

impl FromStr for Handle {
    type Err = ParseHandleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bad = || ParseHandleError::Handle(s.to_owned());
        let (agent, rest) = s.split_once('@').ok_or_else(bad)?;
        let (task, workspace) = match rest.split_once('.') {
            Some((task, workspace)) => (task, Some(workspace)),
            None => (rest, None),
        };
        Ok(Self {
            agent: agent.parse().map_err(|_| bad())?,
            task: task.parse().map_err(|_| bad())?,
            workspace: workspace.map(str::parse).transpose().map_err(|_| bad())?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parses_the_doc_examples() {
        let handle: Handle = "nova@SHOP-42.be".parse().unwrap();
        assert_eq!(handle.agent().as_str(), "nova");
        assert_eq!(handle.task().prefix().as_str(), "SHOP");
        assert_eq!(handle.task().number(), 42);
        assert_eq!(handle.workspace().map(ShortCode::as_str), Some("be"));
        assert_eq!(handle.to_string(), "nova@SHOP-42.be");

        let planner: Handle = "atlas@SHOP-7".parse().unwrap();
        assert_eq!(planner.workspace(), None);
        assert_eq!(planner.to_string(), "atlas@SHOP-7");
    }

    #[test]
    fn constructors_match_parsing() {
        let agent: CodeName = "nova".parse().unwrap();
        let task: TaskKey = "SHOP-42".parse().unwrap();
        let workspace: ShortCode = "be".parse().unwrap();
        assert_eq!(
            Handle::new(agent.clone(), task.clone(), workspace).to_string(),
            "nova@SHOP-42.be"
        );
        assert_eq!(
            Handle::project_level(agent, task).to_string(),
            "nova@SHOP-42"
        );
        assert_eq!(TaskKey::new("SHOP".parse().unwrap(), 0), None);
    }

    #[test]
    fn rejects_bad_task_keys() {
        for bad in [
            "",
            "SHOP",
            "SHOP-",
            "-42",
            "SHOP-0",
            "SHOP-042",
            "shop-42",
            "SHOP-4a",
            "SHOP-+4",
            "SHOP--42",
            "SH-OP-42",
            "SHOP-4294967296",
            "1SHOP-4",
            "ABCDEFGHIJK-1",
        ] {
            assert_eq!(
                bad.parse::<TaskKey>(),
                Err(ParseHandleError::TaskKey(bad.to_owned())),
                "{bad:?}"
            );
        }
        assert_eq!(
            "SHOP-4294967295".parse::<TaskKey>().unwrap().number(),
            u32::MAX
        );
    }

    #[test]
    fn rejects_bad_handles() {
        for bad in [
            "",
            "nova",
            "@SHOP-42",
            "nova@",
            "nova@SHOP-42.",
            "nova@SHOP-42.be.x",
            "Nova@SHOP-42.be",
            "nova@shop-42.be",
            "nova@SHOP-42.BE",
            "nova@@SHOP-42",
            "no va@SHOP-42",
            "nova@SHOP-42@be",
            " nova@SHOP-42",
        ] {
            assert_eq!(
                bad.parse::<Handle>(),
                Err(ParseHandleError::Handle(bad.to_owned())),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn name_length_limits() {
        assert!("a".repeat(32).parse::<CodeName>().is_ok());
        assert!("a".repeat(33).parse::<CodeName>().is_err());
        assert!("a".repeat(16).parse::<ShortCode>().is_ok());
        assert!("a".repeat(17).parse::<ShortCode>().is_err());
        assert!("A".repeat(10).parse::<KeyPrefix>().is_ok());
        assert!("A".repeat(11).parse::<KeyPrefix>().is_err());
        assert!("nova-2_x".parse::<CodeName>().is_ok());
        assert!("2nova".parse::<CodeName>().is_err());
        assert!("-be".parse::<ShortCode>().is_err());
    }

    fn code_name() -> impl Strategy<Value = String> {
        "[a-z][a-z0-9_-]{0,31}"
    }

    fn short_code() -> impl Strategy<Value = String> {
        "[a-z][a-z0-9_-]{0,15}"
    }

    fn task_key() -> impl Strategy<Value = (String, u32)> {
        ("[A-Z][A-Z0-9]{0,9}", 1..=u32::MAX)
    }

    proptest! {
        #[test]
        fn workspace_handles_round_trip(
            agent in code_name(),
            (prefix, number) in task_key(),
            workspace in short_code(),
        ) {
            let text = format!("{agent}@{prefix}-{number}.{workspace}");
            let handle: Handle = text.parse().map_err(|e| TestCaseError::fail(format!("{e}")))?;
            prop_assert_eq!(handle.agent().as_str(), agent.as_str());
            prop_assert_eq!(handle.task().prefix().as_str(), prefix.as_str());
            prop_assert_eq!(handle.task().number(), number);
            prop_assert_eq!(handle.workspace().map(ShortCode::as_str), Some(workspace.as_str()));
            prop_assert_eq!(handle.to_string(), text);
        }

        #[test]
        fn project_level_handles_round_trip(agent in code_name(), (prefix, number) in task_key()) {
            let text = format!("{agent}@{prefix}-{number}");
            let handle: Handle = text.parse().map_err(|e| TestCaseError::fail(format!("{e}")))?;
            prop_assert_eq!(handle.workspace(), None);
            prop_assert_eq!(handle.to_string(), text);
        }

        #[test]
        fn anything_that_parses_prints_back_unchanged(text in "[a-zA-Z0-9@._ -]{0,24}") {
            if let Ok(handle) = text.parse::<Handle>() {
                prop_assert_eq!(handle.to_string(), text);
            }
        }

        #[test]
        fn handles_from_parts_round_trip(
            agent in code_name(),
            (prefix, number) in task_key(),
            workspace in proptest::option::of(short_code()),
        ) {
            let agent: CodeName = agent.parse().map_err(|e| TestCaseError::fail(format!("{e}")))?;
            let prefix: KeyPrefix = prefix.parse().map_err(|e| TestCaseError::fail(format!("{e}")))?;
            let task = TaskKey::new(prefix, number).ok_or_else(|| TestCaseError::fail("zero"))?;
            let handle = match workspace {
                Some(ws) => Handle::new(
                    agent,
                    task,
                    ws.parse().map_err(|e| TestCaseError::fail(format!("{e}")))?,
                ),
                None => Handle::project_level(agent, task),
            };
            prop_assert_eq!(handle.to_string().parse::<Handle>(), Ok(handle));
        }
    }
}
