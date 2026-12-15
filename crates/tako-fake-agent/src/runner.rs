//! Runs a script step by step.
//!
//! Texts in the script may use these placeholders: `{session_id}` (the
//! current session id), `{input}` (the last line read), `{cwd}` (the
//! working directory) and, in the permission prompt, `{tool}` and `{detail}`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::script::{OnDeny, Script, Step};
use crate::transcript::{Entry, TranscriptBuilder, now_rfc3339};

/// Exit code after a denied permission prompt with `on_deny = "exit"`.
pub(crate) const EXIT_DENIED: i32 = 1;
/// Exit code for bad arguments or an invalid script.
pub(crate) const EXIT_USAGE: i32 = 2;
/// Exit code when a step fails: unexpected input, a command that could not
/// start or exited with the wrong code, or a transcript that could not be written.
pub(crate) const EXIT_STEP_FAILED: i32 = 3;
/// Exit code when stdin closes while the agent waits for input.
pub(crate) const EXIT_INPUT_CLOSED: i32 = 4;
/// Exit code when a wait for input times out.
pub(crate) const EXIT_TIMEOUT: i32 = 5;

/// Settings from the command line.
#[derive(Debug, Clone, Default)]
pub(crate) struct Options {
    /// Session id from `--session-id` or `--resume`.
    pub(crate) session_id: Option<String>,
    /// Transcript path template from `--transcript`.
    pub(crate) transcript: Option<String>,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Every step ran; exit with code 0.
    Finished,
    /// Exit with this code.
    Exit(i32),
    /// Abort the process.
    Crash,
}

/// Runs one script against an input channel and two output streams.
pub(crate) struct Runner<'a, O: Write, E: Write> {
    script: &'a Script,
    out: O,
    err: E,
    input: Receiver<String>,
    cwd: String,
    session_id: String,
    last_input: String,
    transcript_template: Option<String>,
    transcript: Option<OpenTranscript>,
}

/// The transcript file of the current session.
struct OpenTranscript {
    builder: TranscriptBuilder,
    file: File,
}

/// A step that could not finish; the run ends with `code`.
struct Stop {
    code: i32,
    message: String,
}

impl Stop {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl<'a, O: Write, E: Write> Runner<'a, O, E> {
    /// Prepares a run. The session id is taken from the options, then the
    /// script, and is generated when neither gives one.
    pub(crate) fn new(
        script: &'a Script,
        options: Options,
        input: Receiver<String>,
        out: O,
        err: E,
    ) -> Self {
        let session_id = options
            .session_id
            .or_else(|| script.agent.session_id.clone())
            .unwrap_or_else(new_session_id);
        let transcript_template = options
            .transcript
            .or_else(|| script.agent.transcript.clone());
        let cwd = std::env::current_dir()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        Self {
            script,
            out,
            err,
            input,
            cwd,
            session_id,
            last_input: String::new(),
            transcript_template,
            transcript: None,
        }
    }

    /// Runs every step and returns how the process should end.
    pub(crate) fn run(&mut self) -> Outcome {
        if self.script.writes_transcript() && self.transcript_template.is_none() {
            let _ = writeln!(
                self.err,
                "fake-agent: the script writes a transcript but no path was given \
                 (use --transcript or agent.transcript)"
            );
            return Outcome::Exit(EXIT_USAGE);
        }
        let mut next = 0;
        while let Some(step) = self.script.steps.get(next) {
            next += 1;
            if let Step::Goto {
                to,
                if_input_contains,
            } = step
            {
                if if_input_contains
                    .as_deref()
                    .is_none_or(|text| self.last_input.contains(text))
                {
                    // Validation made sure every goto names a label.
                    next = self.script.label(to).unwrap_or(self.script.steps.len());
                }
                continue;
            }
            let result = self.step(step);
            let _ = self.out.flush();
            let _ = self.err.flush();
            match result {
                Ok(None) => {}
                Ok(Some(outcome)) => return outcome,
                Err(stop) => {
                    let _ = writeln!(self.err, "fake-agent: {}", stop.message);
                    let _ = self.err.flush();
                    return Outcome::Exit(stop.code);
                }
            }
        }
        Outcome::Finished
    }

    fn step(&mut self, step: &Step) -> Result<Option<Outcome>, Stop> {
        let agent = &self.script.agent;
        match step {
            Step::Print {
                text,
                stderr,
                newline,
            } => {
                let text = self.expand(text, &[]);
                let end = if *newline { "\n" } else { "" };
                let target: &mut dyn Write = if *stderr {
                    &mut self.err
                } else {
                    &mut self.out
                };
                write!(target, "{text}{end}").map_err(io_stop)?;
            }
            Step::Idle {} => {
                let prompt = self.expand(&agent.idle_prompt, &[]);
                write!(self.out, "{prompt}").map_err(io_stop)?;
            }
            Step::Permission {
                tool,
                detail,
                on_deny,
                timeout_ms,
            } => {
                let prompt = self.expand(
                    &agent.permission_prompt,
                    &[("tool", tool), ("detail", detail)],
                );
                write!(self.out, "{prompt}").map_err(io_stop)?;
                self.out.flush().map_err(io_stop)?;
                let answer = self.read_line(*timeout_ms)?;
                let allowed = agent
                    .allow_answers
                    .iter()
                    .any(|allow| allow.eq_ignore_ascii_case(answer.trim()));
                if allowed {
                    let text = self.expand(&agent.allowed_text, &[]);
                    writeln!(self.out, "{text}").map_err(io_stop)?;
                } else {
                    let text = self.expand(&agent.denied_text, &[]);
                    writeln!(self.out, "{text}").map_err(io_stop)?;
                    if *on_deny == OnDeny::Exit {
                        return Ok(Some(Outcome::Exit(EXIT_DENIED)));
                    }
                }
            }
            Step::WaitInput { expect, timeout_ms } => {
                let line = self.read_line(*timeout_ms)?;
                if let Some(expected) = expect
                    && line != *expected
                {
                    return Err(Stop::new(
                        EXIT_STEP_FAILED,
                        format!("expected input {expected:?}, got {line:?}"),
                    ));
                }
            }
            Step::Run {
                argv,
                expect_code,
                cwd,
            } => self.run_command(argv, *expect_code, cwd.as_deref())?,
            Step::SessionId {} => {
                let line = self.expand(&agent.session_id_line, &[]);
                writeln!(self.out, "{line}").map_err(io_stop)?;
            }
            Step::Transcript {
                kind,
                text,
                tool,
                input,
                tokens,
            } => {
                let text = self.expand(text, &[]);
                let entry = Entry {
                    kind: *kind,
                    text: &text,
                    tool: tool.as_deref(),
                    input: input.as_ref(),
                    tokens: *tokens,
                };
                self.write_transcript(entry)?;
            }
            Step::Clear {} => {
                self.session_id = new_session_id();
                self.transcript = None;
                let text = self.expand(&agent.clear_text, &[]);
                writeln!(self.out, "{text}").map_err(io_stop)?;
            }
            Step::Sleep { ms } => thread::sleep(Duration::from_millis(*ms)),
            Step::Crash { message } => {
                if let Some(message) = message {
                    let message = self.expand(message, &[]);
                    writeln!(self.err, "{message}").map_err(io_stop)?;
                }
                return Ok(Some(Outcome::Crash));
            }
            Step::Exit { code } => return Ok(Some(Outcome::Exit(*code))),
            Step::Label { .. } | Step::Goto { .. } => {}
            Step::WaitFile { path, timeout_ms } => {
                let path = PathBuf::from(self.expand(path, &[]));
                let ms = timeout_ms.unwrap_or(60_000);
                let deadline = std::time::Instant::now() + Duration::from_millis(ms);
                while !path.exists() {
                    if std::time::Instant::now() >= deadline {
                        return Err(Stop::new(
                            EXIT_TIMEOUT,
                            format!("{} did not appear within {ms} ms", path.display()),
                        ));
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
            Step::WriteFile { path, text } => {
                let path = PathBuf::from(self.expand(path, &[]));
                let text = self.expand(text, &[]);
                if let Some(parent) = path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    fs::create_dir_all(parent).map_err(io_stop)?;
                }
                fs::write(&path, text).map_err(io_stop)?;
            }
        }
        Ok(None)
    }

    /// Reads one line from the input channel, without its line ending.
    fn read_line(&mut self, timeout_ms: Option<u64>) -> Result<String, Stop> {
        let line = match timeout_ms {
            None => self.input.recv().map_err(|_| closed_stop())?,
            Some(ms) => {
                self.input
                    .recv_timeout(Duration::from_millis(ms))
                    .map_err(|err| match err {
                        RecvTimeoutError::Timeout => {
                            Stop::new(EXIT_TIMEOUT, format!("no input within {ms} ms"))
                        }
                        RecvTimeoutError::Disconnected => closed_stop(),
                    })?
            }
        };
        let line = line.trim_end_matches(['\r', '\n']).to_owned();
        self.last_input.clone_from(&line);
        Ok(line)
    }

    /// Runs a command from argv, never through a shell, and copies its
    /// output to the agent's own stdout and stderr.
    fn run_command(
        &mut self,
        argv: &[String],
        expect_code: Option<i32>,
        cwd: Option<&str>,
    ) -> Result<(), Stop> {
        let argv: Vec<String> = argv.iter().map(|arg| self.expand(arg, &[])).collect();
        let Some((program, args)) = argv.split_first() else {
            return Err(Stop::new(EXIT_STEP_FAILED, "run needs a non-empty argv"));
        };
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::null());
        if let Some(cwd) = cwd {
            command.current_dir(self.expand(cwd, &[]));
        }
        let output = command.output().map_err(|err| {
            Stop::new(
                EXIT_STEP_FAILED,
                format!("could not run {program:?}: {err}"),
            )
        })?;
        self.out.write_all(&output.stdout).map_err(io_stop)?;
        self.err.write_all(&output.stderr).map_err(io_stop)?;
        if let Some(expected) = expect_code
            && output.status.code() != Some(expected)
        {
            return Err(Stop::new(
                EXIT_STEP_FAILED,
                format!(
                    "{program:?} exited with {}, expected {expected}",
                    output.status
                ),
            ));
        }
        Ok(())
    }

    fn write_transcript(&mut self, entry: Entry<'_>) -> Result<(), Stop> {
        if self.transcript.is_none() {
            let template = self.transcript_template.clone().unwrap_or_default();
            let path = PathBuf::from(self.expand(&template, &[]));
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent).map_err(|err| transcript_stop(&path, &err))?;
            }
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|err| transcript_stop(&path, &err))?;
            let mut builder =
                TranscriptBuilder::new(&self.session_id, &self.cwd, &self.script.agent.model);
            // A resumed session appends to its transcript.
            builder.resume(&fs::read_to_string(&path).unwrap_or_default());
            self.transcript = Some(OpenTranscript { builder, file });
        }
        if let Some(open) = self.transcript.as_mut() {
            let line = open.builder.line(entry, &now_rfc3339());
            writeln!(open.file, "{line}")
                .and_then(|()| open.file.flush())
                .map_err(|err| {
                    Stop::new(
                        EXIT_STEP_FAILED,
                        format!("could not write the transcript: {err}"),
                    )
                })?;
        }
        Ok(())
    }

    /// Expands `{session_id}`, `{input}`, `{cwd}` and the extra placeholders.
    fn expand(&self, text: &str, extra: &[(&str, &str)]) -> String {
        let mut text = text
            .replace("{session_id}", &self.session_id)
            .replace("{input}", &self.last_input)
            .replace("{cwd}", &self.cwd);
        for (name, value) in extra {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
}

fn io_stop(err: io::Error) -> Stop {
    Stop::new(EXIT_STEP_FAILED, format!("could not write output: {err}"))
}

fn closed_stop() -> Stop {
    Stop::new(EXIT_INPUT_CLOSED, "stdin closed while waiting for input")
}

fn transcript_stop(path: &std::path::Path, err: &io::Error) -> Stop {
    Stop::new(
        EXIT_STEP_FAILED,
        format!("could not open the transcript {}: {err}", path.display()),
    )
}

/// A new uuid-shaped session id, unique per process and call.
pub(crate) fn new_session_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let seed = format!(
        "{nanos}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let a = mix(&seed, 1);
    let b = mix(&seed, 2);
    format!(
        "{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0x0fff,
        0x8000 | ((b >> 48) & 0x3fff),
        b & 0xffff_ffff_ffff
    )
}

/// FNV-1a over the seed and a salt.
fn mix(seed: &str, salt: u8) -> u64 {
    seed.bytes()
        .chain([salt])
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::{
        EXIT_DENIED, EXIT_INPUT_CLOSED, EXIT_STEP_FAILED, EXIT_TIMEOUT, EXIT_USAGE, Options,
        Outcome, Runner, new_session_id,
    };
    use crate::script::Script;

    /// Runs a script with the given input lines and returns the outcome,
    /// stdout and stderr.
    fn run_with(script: &str, input: &[&str], options: Options) -> (Outcome, String, String) {
        let script = Script::parse(script).unwrap();
        let (tx, rx) = mpsc::channel();
        for line in input {
            tx.send(format!("{line}\n")).unwrap();
        }
        drop(tx);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let outcome = Runner::new(&script, options, rx, &mut out, &mut err).run();
        (
            outcome,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    fn run(script: &str, input: &[&str]) -> (Outcome, String, String) {
        run_with(script, input, Options::default())
    }

    #[test]
    fn an_empty_script_finishes_silently() {
        assert_eq!(
            run("", &[]),
            (Outcome::Finished, String::new(), String::new())
        );
    }

    #[test]
    fn print_writes_to_stdout_or_stderr() {
        let (outcome, out, err) = run(
            r#"
            [[step]]
            action = "print"
            text = "hello"
            [[step]]
            action = "print"
            text = "no newline"
            newline = false
            [[step]]
            action = "print"
            text = "warning"
            stderr = true
            "#,
            &[],
        );
        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(out, "hello\nno newline");
        assert_eq!(err, "warning\n");
    }

    #[test]
    fn idle_shows_the_prompt_and_wait_input_reads_a_line() {
        let (outcome, out, _) = run(
            r#"
            [agent]
            idle_prompt = "ready> "
            [[step]]
            action = "idle"
            [[step]]
            action = "wait_input"
            expect = "do it"
            [[step]]
            action = "print"
            text = "you said {input}"
            "#,
            &["do it"],
        );
        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(out, "ready> you said do it\n");
    }

    #[test]
    fn windows_line_endings_are_stripped_from_input() {
        let (outcome, _, _) = run(
            "[[step]]\naction = \"wait_input\"\nexpect = \"go\"\n",
            &["go\r"],
        );
        assert_eq!(outcome, Outcome::Finished);
    }

    #[test]
    fn unexpected_input_fails_the_step() {
        let (outcome, _, err) = run(
            "[[step]]\naction = \"wait_input\"\nexpect = \"yes\"\n",
            &["no"],
        );
        assert_eq!(outcome, Outcome::Exit(EXIT_STEP_FAILED));
        assert!(err.contains(r#"expected input "yes", got "no""#), "{err}");
    }

    #[test]
    fn closed_input_ends_the_run() {
        let (outcome, _, err) = run("[[step]]\naction = \"wait_input\"\n", &[]);
        assert_eq!(outcome, Outcome::Exit(EXIT_INPUT_CLOSED));
        assert!(err.contains("stdin closed"));
    }

    #[test]
    fn a_wait_can_time_out() {
        let script = Script::parse("[[step]]\naction = \"wait_input\"\ntimeout_ms = 20\n").unwrap();
        let (_tx, rx) = mpsc::channel::<String>();
        let mut err = Vec::new();
        let outcome = Runner::new(&script, Options::default(), rx, Vec::new(), &mut err).run();
        assert_eq!(outcome, Outcome::Exit(EXIT_TIMEOUT));
        assert!(
            String::from_utf8(err)
                .unwrap()
                .contains("no input within 20 ms")
        );
    }

    const PERMISSION: &str = r#"
        [[step]]
        action = "permission"
        tool = "Bash"
        detail = "rm -rf build"
        [[step]]
        action = "print"
        text = "after"
    "#;

    #[test]
    fn permission_prompts_and_accepts_an_allow_answer() {
        let (outcome, out, _) = run(PERMISSION, &["Y"]);
        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(
            out,
            "Allow Bash: rm -rf build\nDo you want to proceed? (y/n) Allowed.\nafter\n"
        );
    }

    #[test]
    fn permission_denial_continues_by_default() {
        let (outcome, out, _) = run(PERMISSION, &["n"]);
        assert_eq!(outcome, Outcome::Finished);
        assert!(out.ends_with("Denied.\nafter\n"), "{out}");
    }

    #[test]
    fn permission_denial_can_exit() {
        let (outcome, out, _) = run(
            "[[step]]\naction = \"permission\"\ntool = \"Edit\"\non_deny = \"exit\"\n\
             [[step]]\naction = \"print\"\ntext = \"after\"\n",
            &["no"],
        );
        assert_eq!(outcome, Outcome::Exit(EXIT_DENIED));
        assert!(!out.contains("after"));
    }

    #[test]
    fn session_id_comes_from_options_then_script() {
        let script = "[agent]\nsession_id = \"from-script\"\n[[step]]\naction = \"session_id\"\n";
        let (_, out, _) = run(script, &[]);
        assert_eq!(out, "Session ID: from-script\n");
        let options = Options {
            session_id: Some("from-flag".to_owned()),
            transcript: None,
        };
        let (_, out, _) = run_with(script, &[], options);
        assert_eq!(out, "Session ID: from-flag\n");
    }

    #[test]
    fn generated_session_ids_are_unique_and_uuid_shaped() {
        let a = new_session_id();
        let b = new_session_id();
        assert_ne!(a, b);
        let parts: Vec<usize> = a.split('-').map(str::len).collect();
        assert_eq!(parts, [8, 4, 4, 4, 12]);
        assert!(a.chars().all(|c| c == '-' || c.is_ascii_hexdigit()));
        assert_eq!(a.as_bytes()[14], b'4');
    }

    #[test]
    fn clear_starts_a_new_session() {
        let (outcome, out, _) = run(
            "[agent]\nsession_id = \"first\"\n\
             [[step]]\naction = \"clear\"\n[[step]]\naction = \"session_id\"\n",
            &[],
        );
        assert_eq!(outcome, Outcome::Finished);
        let lines: Vec<&str> = out.lines().collect();
        let new_id = lines[1].strip_prefix("Session ID: ").unwrap();
        assert_ne!(new_id, "first");
        assert_eq!(
            lines[0],
            format!("Conversation cleared. New session: {new_id}")
        );
    }

    #[test]
    fn exit_and_crash_end_the_run_early() {
        let (outcome, out, _) = run(
            "[[step]]\naction = \"exit\"\ncode = 9\n[[step]]\naction = \"print\"\ntext = \"x\"\n",
            &[],
        );
        assert_eq!((outcome, out.as_str()), (Outcome::Exit(9), ""));

        let (outcome, _, err) = run(
            "[[step]]\naction = \"crash\"\nmessage = \"boom {session_id}\"\n\
             [agent]\nsession_id = \"s\"\n",
            &[],
        );
        assert_eq!((outcome, err.as_str()), (Outcome::Crash, "boom s\n"));
    }

    #[test]
    fn a_command_that_cannot_start_fails_the_step() {
        let (outcome, _, err) = run(
            "[[step]]\naction = \"run\"\nargv = [\"tako-no-such-program-xyz\"]\n",
            &[],
        );
        assert_eq!(outcome, Outcome::Exit(EXIT_STEP_FAILED));
        assert!(err.contains("could not run"), "{err}");
    }

    #[test]
    fn a_transcript_needs_a_path() {
        let (outcome, _, err) = run(
            "[[step]]\naction = \"transcript\"\nkind = \"user\"\ntext = \"hi\"\n",
            &[],
        );
        assert_eq!(outcome, Outcome::Exit(EXIT_USAGE));
        assert!(err.contains("--transcript"));
    }

    #[test]
    fn transcript_lines_go_to_one_file_per_session() {
        let dir = std::env::temp_dir().join(format!("tako-fake-agent-unit-{}", new_session_id()));
        let template = dir.join("{session_id}.jsonl").display().to_string();
        let script = r#"
            [agent]
            session_id = "one"
            [[step]]
            action = "transcript"
            kind = "user"
            text = "hi"
            [[step]]
            action = "transcript"
            kind = "assistant"
            text = "hello"
            [[step]]
            action = "clear"
            [[step]]
            action = "transcript"
            kind = "user"
            text = "again"
        "#;
        let options = Options {
            session_id: None,
            transcript: Some(template),
        };
        let (outcome, out, _) = run_with(script, &[], options);
        assert_eq!(outcome, Outcome::Finished);

        let first = std::fs::read_to_string(dir.join("one.jsonl")).unwrap();
        assert_eq!(first.lines().count(), 2);
        let new_id = out.trim().rsplit(' ').next().unwrap();
        let second = std::fs::read_to_string(dir.join(format!("{new_id}.jsonl"))).unwrap();
        assert_eq!(second.lines().count(), 1);
        assert!(second.contains(r#""content":"again""#));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn goto_branches_on_the_last_input() {
        let script = "[[step]]\naction = \"label\"\nname = \"read\"\n\
             [[step]]\naction = \"wait_input\"\n\
             [[step]]\naction = \"goto\"\nto = \"plan\"\nif_input_contains = \"PLAN\"\n\
             [[step]]\naction = \"goto\"\nto = \"read\"\n\
             [[step]]\naction = \"label\"\nname = \"plan\"\n\
             [[step]]\naction = \"print\"\ntext = \"planning {input}\"\n";
        let (outcome, out, _) = run(script, &["hello", "noise", "PLAN SHOP-1"]);
        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(out, "planning PLAN SHOP-1\n");
    }

    #[test]
    fn write_file_then_wait_file_sees_it() {
        let dir = std::env::temp_dir().join(format!("fake-agent-{}", new_session_id()));
        let path = dir.join("gate").join("open");
        let path = path.display().to_string().replace('\\', "\\\\");
        let script = format!(
            "[[step]]\naction = \"write_file\"\npath = \"{path}\"\ntext = \"s={{session_id}}\"\n\
             [[step]]\naction = \"wait_file\"\npath = \"{path}\"\ntimeout_ms = 1000\n\
             [[step]]\naction = \"print\"\ntext = \"open\"\n"
        );
        let (outcome, out, _) = run(&script, &[]);
        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(out, "open\n");
        let written = std::fs::read_to_string(dir.join("gate").join("open")).unwrap();
        assert!(written.starts_with("s="), "{written}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn wait_file_times_out() {
        let (outcome, _, err) = run(
            "[[step]]\naction = \"wait_file\"\npath = \"no/such/fake-agent-gate\"\ntimeout_ms = 50\n",
            &[],
        );
        assert_eq!(outcome, Outcome::Exit(EXIT_TIMEOUT));
        assert!(err.contains("did not appear"), "{err}");
    }
}
