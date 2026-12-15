//! The TOML script format the fake agent follows.
//!
//! A script has an optional `[agent]` table that sets how the agent looks
//! (its prompts and the lines Tako's adapters match) and a list of
//! `[[step]]` tables, each with an `action`. See the crate docs in
//! `main.rs` for a full example.

use serde::Deserialize;

/// A parsed and validated script.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Script {
    /// How the agent presents itself.
    #[serde(default)]
    pub(crate) agent: AgentConfig,
    /// The steps, run in order.
    #[serde(default, rename = "step")]
    pub(crate) steps: Vec<Step>,
}

/// How the fake agent presents itself. Every text may use the placeholders
/// listed on [`crate::runner`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct AgentConfig {
    /// Name written into transcripts as the model.
    pub(crate) model: String,
    /// Printed, without a newline, when the agent is idle and ready for input.
    pub(crate) idle_prompt: String,
    /// Printed, without a newline, before waiting for a permission answer.
    pub(crate) permission_prompt: String,
    /// Printed after a permission answer that allows the tool.
    pub(crate) allowed_text: String,
    /// Printed after a permission answer that denies the tool.
    pub(crate) denied_text: String,
    /// Answers (case-insensitive) that allow a tool; anything else denies it.
    pub(crate) allow_answers: Vec<String>,
    /// Printed by `session_id`, for adapters that capture the session id.
    pub(crate) session_id_line: String,
    /// Printed by `clear`, for adapters that detect a cleared conversation.
    pub(crate) clear_text: String,
    /// Session id to use when none is given with `--session-id` or `--resume`.
    pub(crate) session_id: Option<String>,
    /// Transcript path template, used when `--transcript` is not given.
    pub(crate) transcript: Option<String>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            model: "fake-agent".to_owned(),
            idle_prompt: "> ".to_owned(),
            permission_prompt: "Allow {tool}: {detail}\nDo you want to proceed? (y/n) ".to_owned(),
            allowed_text: "Allowed.".to_owned(),
            denied_text: "Denied.".to_owned(),
            allow_answers: vec!["y".to_owned(), "yes".to_owned(), "1".to_owned()],
            session_id_line: "Session ID: {session_id}".to_owned(),
            clear_text: "Conversation cleared. New session: {session_id}".to_owned(),
            session_id: None,
            transcript: None,
        }
    }
}

/// One scripted action.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Step {
    /// Print text to stdout (or stderr).
    Print {
        /// The text; placeholders are expanded.
        text: String,
        /// Print to stderr instead of stdout.
        #[serde(default)]
        stderr: bool,
        /// End with a newline (default true).
        #[serde(default = "yes")]
        newline: bool,
    },
    /// Show the idle prompt. Does not read input; follow with `wait_input`.
    Idle {},
    /// Show a permission prompt and wait for one answer line.
    Permission {
        /// The tool asking, such as `Bash`.
        tool: String,
        /// What it wants to do, such as the command line.
        #[serde(default)]
        detail: String,
        /// What happens on a denial.
        #[serde(default)]
        on_deny: OnDeny,
        /// Give up waiting after this long (exit code 5).
        timeout_ms: Option<u64>,
    },
    /// Wait for one line of input.
    WaitInput {
        /// The line must equal this, or the agent exits with code 3.
        expect: Option<String>,
        /// Give up waiting after this long (exit code 5).
        timeout_ms: Option<u64>,
    },
    /// Run a command from an argv list (never through a shell). Its output
    /// goes straight to the agent's stdout and stderr.
    Run {
        /// Program and arguments; placeholders are expanded in each.
        argv: Vec<String>,
        /// The command must exit with this code, or the agent exits with code 3.
        expect_code: Option<i32>,
        /// Working directory for the command.
        cwd: Option<String>,
    },
    /// Print the session id line, for adapters that capture it.
    SessionId {},
    /// Append one line to the transcript in `claude_jsonl` format.
    Transcript {
        /// What kind of entry to write.
        kind: EntryKind,
        /// Message text, or the tool result's content.
        #[serde(default)]
        text: String,
        /// Tool name, for `tool_use`.
        tool: Option<String>,
        /// Tool input, for `tool_use`.
        input: Option<toml::Table>,
        /// Output tokens reported for `assistant` and `tool_use` entries.
        #[serde(default)]
        tokens: u64,
    },
    /// Clear the conversation: print the clear line and start a new session
    /// id and transcript.
    Clear {},
    /// Pause.
    Sleep {
        /// Milliseconds to sleep.
        ms: u64,
    },
    /// Abort the process abnormally, like a crash.
    Crash {
        /// Printed to stderr first.
        message: Option<String>,
    },
    /// Exit with a code.
    Exit {
        /// The exit code.
        code: i32,
    },
    /// A place `goto` can jump to; does nothing itself.
    Label {
        /// The label's name, unique in the script.
        name: String,
    },
    /// Jump to a label, always or only when the last input line contains some text.
    Goto {
        /// The label to jump to.
        to: String,
        /// Jump only when the last line read by `wait_input` contains this.
        if_input_contains: Option<String>,
    },
    /// Wait until a file exists (a gate a test opens).
    WaitFile {
        /// The file; placeholders are expanded.
        path: String,
        /// Give up waiting after this long (exit code 5); default 60 s.
        timeout_ms: Option<u64>,
    },
    /// Write a file, creating its folders (an agent editing code).
    WriteFile {
        /// The file, relative to the working directory; placeholders are expanded.
        path: String,
        /// The contents; placeholders are expanded.
        text: String,
    },
}

/// What a denied permission prompt does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OnDeny {
    /// Print the denied text and go on with the next step.
    #[default]
    Continue,
    /// Print the denied text and exit with code 1.
    Exit,
}

/// The kinds of `claude_jsonl` transcript entry the fake agent writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EntryKind {
    /// A user message.
    User,
    /// An assistant text message.
    Assistant,
    /// An assistant tool call.
    ToolUse,
    /// The result of the last tool call, sent back as a user message.
    ToolResult,
}

fn yes() -> bool {
    true
}

/// A script that could not be read or does not make sense.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScriptError(pub(crate) String);

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ScriptError {}

impl Script {
    /// Parses and validates a script from TOML text.
    pub(crate) fn parse(text: &str) -> Result<Self, ScriptError> {
        let script: Script =
            toml::from_str(text).map_err(|err| ScriptError(format!("invalid script: {err}")))?;
        script.validate()?;
        Ok(script)
    }

    /// Whether any step writes to the transcript.
    pub(crate) fn writes_transcript(&self) -> bool {
        self.steps
            .iter()
            .any(|step| matches!(step, Step::Transcript { .. }))
    }

    /// The names of the script's labels, in order.
    fn labels(&self) -> impl Iterator<Item = &String> {
        self.steps.iter().filter_map(|step| match step {
            Step::Label { name } => Some(name),
            _ => None,
        })
    }

    /// The index of the step with this label.
    pub(crate) fn label(&self, name: &str) -> Option<usize> {
        self.steps
            .iter()
            .position(|step| matches!(step, Step::Label { name: n } if n == name))
    }

    fn validate(&self) -> Result<(), ScriptError> {
        if self.agent.allow_answers.is_empty() {
            return Err(ScriptError(
                "agent.allow_answers must list at least one answer".to_owned(),
            ));
        }
        for (index, step) in self.steps.iter().enumerate() {
            let at = |msg: &str| ScriptError(format!("step {}: {msg}", index + 1));
            match step {
                Step::Goto { to, .. } if !self.labels().any(|l| l == to) => {
                    return Err(at(&format!("goto names no label {to:?}")));
                }
                Step::Label { name } if self.labels().filter(|l| *l == name).count() > 1 => {
                    return Err(at(&format!("label {name:?} is used twice")));
                }
                Step::Permission { tool, .. } if tool.trim().is_empty() => {
                    return Err(at("permission needs a tool"));
                }
                Step::Run { argv, .. } if argv.first().is_none_or(|p| p.is_empty()) => {
                    return Err(at("run needs a non-empty argv"));
                }
                Step::Transcript {
                    kind: EntryKind::ToolUse,
                    tool: None,
                    ..
                } => return Err(at("a tool_use entry needs a tool")),
                Step::Transcript {
                    kind,
                    tool: Some(_),
                    ..
                } if *kind != EntryKind::ToolUse => {
                    return Err(at("only a tool_use entry takes a tool"));
                }
                Step::Transcript {
                    kind,
                    input: Some(_),
                    ..
                } if *kind != EntryKind::ToolUse => {
                    return Err(at("only a tool_use entry takes an input"));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{AgentConfig, EntryKind, OnDeny, Script, Step};

    fn parse(text: &str) -> Script {
        Script::parse(text).unwrap()
    }

    fn error(text: &str) -> String {
        Script::parse(text).unwrap_err().0
    }

    #[test]
    fn an_empty_script_has_defaults_and_no_steps() {
        let script = parse("");
        assert_eq!(script.agent, AgentConfig::default());
        assert!(script.steps.is_empty());
        assert!(!script.writes_transcript());
    }

    #[test]
    fn agent_settings_override_defaults() {
        let script = parse(
            r#"
            [agent]
            idle_prompt = "claude> "
            session_id = "abc"
            transcript = "t/{session_id}.jsonl"
            allow_answers = ["ok"]
            "#,
        );
        assert_eq!(script.agent.idle_prompt, "claude> ");
        assert_eq!(script.agent.session_id.as_deref(), Some("abc"));
        assert_eq!(
            script.agent.transcript.as_deref(),
            Some("t/{session_id}.jsonl")
        );
        assert_eq!(script.agent.allow_answers, ["ok"]);
        assert_eq!(script.agent.denied_text, "Denied.");
    }

    #[test]
    fn every_action_parses() {
        let script = parse(
            r#"
            [[step]]
            action = "print"
            text = "hello"

            [[step]]
            action = "print"
            text = "oops"
            stderr = true
            newline = false

            [[step]]
            action = "idle"

            [[step]]
            action = "permission"
            tool = "Bash"
            detail = "rm -rf build"
            on_deny = "exit"
            timeout_ms = 500

            [[step]]
            action = "wait_input"
            expect = "go"

            [[step]]
            action = "run"
            argv = ["git", "--version"]
            expect_code = 0
            cwd = "."

            [[step]]
            action = "session_id"

            [[step]]
            action = "transcript"
            kind = "tool_use"
            tool = "Bash"
            input = { command = "ls" }
            tokens = 12

            [[step]]
            action = "clear"

            [[step]]
            action = "sleep"
            ms = 10

            [[step]]
            action = "crash"
            message = "boom"

            [[step]]
            action = "exit"
            code = 7
            "#,
        );
        let mut input = toml::Table::new();
        input.insert("command".to_owned(), toml::Value::from("ls"));
        assert_eq!(
            script.steps,
            [
                Step::Print {
                    text: "hello".to_owned(),
                    stderr: false,
                    newline: true
                },
                Step::Print {
                    text: "oops".to_owned(),
                    stderr: true,
                    newline: false
                },
                Step::Idle {},
                Step::Permission {
                    tool: "Bash".to_owned(),
                    detail: "rm -rf build".to_owned(),
                    on_deny: OnDeny::Exit,
                    timeout_ms: Some(500)
                },
                Step::WaitInput {
                    expect: Some("go".to_owned()),
                    timeout_ms: None
                },
                Step::Run {
                    argv: vec!["git".to_owned(), "--version".to_owned()],
                    expect_code: Some(0),
                    cwd: Some(".".to_owned())
                },
                Step::SessionId {},
                Step::Transcript {
                    kind: EntryKind::ToolUse,
                    text: String::new(),
                    tool: Some("Bash".to_owned()),
                    input: Some(input),
                    tokens: 12
                },
                Step::Clear {},
                Step::Sleep { ms: 10 },
                Step::Crash {
                    message: Some("boom".to_owned())
                },
                Step::Exit { code: 7 },
            ]
        );
        assert!(script.writes_transcript());
    }

    #[test]
    fn permission_defaults_to_continue_on_deny() {
        let script = parse("[[step]]\naction = \"permission\"\ntool = \"Edit\"\n");
        assert_eq!(
            script.steps,
            [Step::Permission {
                tool: "Edit".to_owned(),
                detail: String::new(),
                on_deny: OnDeny::Continue,
                timeout_ms: None
            }]
        );
    }

    #[test]
    fn unknown_actions_are_rejected() {
        assert!(error("[[step]]\naction = \"dance\"\n").contains("dance"));
    }

    #[test]
    fn unknown_fields_are_rejected() {
        assert!(
            error("[[step]]\naction = \"print\"\ntext = \"a\"\ncolour = \"red\"\n")
                .contains("colour")
        );
        assert!(error("[agent]\nprompt = \"> \"\n").contains("prompt"));
        assert!(error("[[step]]\naction = \"idle\"\ntext = \"x\"\n").contains("text"));
        assert!(error("[[steps]]\naction = \"idle\"\n").contains("steps"));
    }

    #[test]
    fn missing_required_fields_are_rejected() {
        assert!(error("[[step]]\naction = \"print\"\n").contains("text"));
        assert!(error("[[step]]\naction = \"exit\"\n").contains("code"));
        assert!(error("[[step]]\naction = \"run\"\n").contains("argv"));
        assert!(error("[[step]]\nkind = \"user\"\n").contains("action"));
    }

    #[test]
    fn wrong_types_are_rejected() {
        assert!(!error("[[step]]\naction = \"exit\"\ncode = \"one\"\n").is_empty());
        assert!(!error("[[step]]\naction = \"run\"\nargv = \"git status\"\n").is_empty());
        assert!(!error("[[step]]\naction = \"transcript\"\nkind = \"system\"\n").is_empty());
    }

    #[test]
    fn invalid_toml_is_rejected() {
        assert!(error("[[step]\n").starts_with("invalid script"));
    }

    #[test]
    fn semantic_errors_name_the_step() {
        assert_eq!(
            error("[[step]]\naction = \"idle\"\n[[step]]\naction = \"run\"\nargv = []\n"),
            "step 2: run needs a non-empty argv"
        );
        assert_eq!(
            error("[[step]]\naction = \"run\"\nargv = [\"\"]\n"),
            "step 1: run needs a non-empty argv"
        );
        assert_eq!(
            error("[[step]]\naction = \"permission\"\ntool = \" \"\n"),
            "step 1: permission needs a tool"
        );
        assert_eq!(
            error("[[step]]\naction = \"transcript\"\nkind = \"tool_use\"\n"),
            "step 1: a tool_use entry needs a tool"
        );
        assert_eq!(
            error("[[step]]\naction = \"transcript\"\nkind = \"user\"\ntool = \"Bash\"\n"),
            "step 1: only a tool_use entry takes a tool"
        );
        assert_eq!(
            error("[[step]]\naction = \"transcript\"\nkind = \"assistant\"\ninput = { a = 1 }\n"),
            "step 1: only a tool_use entry takes an input"
        );
        assert_eq!(
            error("[agent]\nallow_answers = []\n"),
            "agent.allow_answers must list at least one answer"
        );
    }

    #[test]
    fn goto_needs_a_known_label_and_labels_are_unique() {
        assert!(error("[[step]]\naction = \"goto\"\nto = \"nowhere\"\n").contains("no label"),);
        assert!(
            error(
                "[[step]]\naction = \"label\"\nname = \"a\"\n\
                 [[step]]\naction = \"label\"\nname = \"a\"\n"
            )
            .contains("used twice")
        );
        let script = parse(
            "[[step]]\naction = \"label\"\nname = \"a\"\n\
             [[step]]\naction = \"goto\"\nto = \"a\"\nif_input_contains = \"x\"\n",
        );
        assert_eq!(script.label("a"), Some(0));
    }
}
