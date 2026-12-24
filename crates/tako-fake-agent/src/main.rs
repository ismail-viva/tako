//! Scripted stand-in for agent CLIs, used by Tako's tests.
//!
//! `tako-fake-agent --script <file.toml>` follows a TOML script so tests can
//! drive the same moments a real agent CLI shows: output, an idle prompt,
//! a permission prompt, a command it runs, a session id to capture,
//! `claude_jsonl` transcript lines, a cleared conversation, a crash and an
//! exit code. It reads input one line at a time from stdin.
//!
//! ```toml
//! [agent]                      # all optional; defaults shown in script.rs
//! idle_prompt = "> "
//! transcript = "{session_id}.jsonl"
//!
//! [[step]]
//! action = "session_id"         # prints "Session ID: <id>"
//!
//! [[step]]
//! action = "idle"               # prints the idle prompt
//!
//! [[step]]
//! action = "wait_input"         # reads one line
//! expect = "export the csv"
//!
//! [[step]]
//! action = "permission"         # prompts and reads y or n
//! tool = "Bash"
//! detail = "cargo test"
//!
//! [[step]]
//! action = "run"                # argv only, never a shell
//! argv = ["git", "status", "--short"]
//!
//! [[step]]
//! action = "transcript"         # one claude_jsonl line
//! kind = "assistant"
//! text = "Done."
//!
//! [[step]]
//! action = "exit"
//! code = 0
//! ```
//!
//! Other actions: `print`, `clear`, `sleep` and `crash`. Exit codes: 0 when
//! the script ends, the code of an `exit` step, 1 after a denial with
//! `on_deny = "exit"`, 2 for bad arguments or an invalid script, 3 when a
//! step fails, 4 when stdin closes during a wait, 5 when a wait times out.
//! A `crash` aborts the process.

mod runner;
mod script;
mod transcript;

use std::io::{self, BufRead};
use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;

use runner::{EXIT_USAGE, Options, Outcome, Runner};
use script::Script;

const USAGE: &str = "\
usage: tako-fake-agent --script <file.toml> [--session-id <id> | --resume <id>] [--transcript <path>] [--model <name>]

  --script <file>      the TOML script to follow (or set TAKO_FAKE_AGENT_SCRIPT)
  --session-id <id>    use this session id (like `claude --session-id`)
  --resume <id>        resume this session id (like `claude --resume`)
  --transcript <path>  transcript path template; {session_id} is replaced
  --model <name>       accepted as agent CLIs do, and not used
  --check              parse the script, report errors and exit
  --version            print the version";

/// Command-line arguments.
#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    script: Option<String>,
    options_session_id: Option<String>,
    transcript: Option<String>,
    check: bool,
    version: bool,
    help: bool,
}

/// Name and version of this binary, for `--version` style output.
fn banner() -> String {
    format!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"))
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--script" => parsed.script = Some(value("--script")?),
            "--session-id" | "--resume" => {
                if parsed.options_session_id.is_some() {
                    return Err("give only one of --session-id and --resume".to_owned());
                }
                parsed.options_session_id = Some(value(&arg)?);
            }
            "--transcript" => parsed.transcript = Some(value("--transcript")?),
            // Tako passes a session its model as real CLIs take it; the script decides the rest.
            "--model" => drop(value("--model")?),
            "--check" => parsed.check = true,
            "--version" | "-V" => parsed.version = true,
            "--help" | "-h" => parsed.help = true,
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    Ok(parsed)
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(err) => return usage_error(&err),
    };
    if args.help {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    if args.version {
        println!("{}", banner());
        return ExitCode::SUCCESS;
    }
    let Some(path) = args
        .script
        .clone()
        .or_else(|| std::env::var("TAKO_FAKE_AGENT_SCRIPT").ok())
    else {
        return usage_error("no script given");
    };
    let script = match std::fs::read_to_string(&path)
        .map_err(|err| format!("could not read {path}: {err}"))
        .and_then(|text| Script::parse(&text).map_err(|err| format!("{path}: {err}")))
    {
        Ok(script) => script,
        Err(err) => {
            eprintln!("fake-agent: {err}");
            return exit_code(EXIT_USAGE);
        }
    };
    if args.check {
        println!("{path}: ok, {} steps", script.steps.len());
        return ExitCode::SUCCESS;
    }

    let (tx, rx) = mpsc::channel();
    // Read stdin on its own thread so waits can time out. The thread ends
    // when stdin closes or the process exits.
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let options = Options {
        session_id: args.options_session_id,
        transcript: args.transcript,
    };
    let outcome = Runner::new(&script, options, rx, io::stdout(), io::stderr()).run();
    match outcome {
        Outcome::Finished => ExitCode::SUCCESS,
        Outcome::Exit(code) => exit_code(code),
        Outcome::Crash => std::process::abort(),
    }
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("fake-agent: {message}\n\n{USAGE}");
    exit_code(EXIT_USAGE)
}

/// Exits with any code the script asks for, including ones `ExitCode`
/// cannot hold (above 255 or negative).
fn exit_code(code: i32) -> ExitCode {
    match u8::try_from(code) {
        Ok(code) => ExitCode::from(code),
        Err(_) => std::process::exit(code),
    }
}

#[cfg(test)]
mod tests {
    use super::{Args, banner, parse_args};

    fn args(list: &[&str]) -> Result<Args, String> {
        parse_args(list.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn banner_names_the_binary_and_version() {
        assert_eq!(
            banner(),
            concat!("tako-fake-agent ", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn arguments_parse() {
        assert_eq!(
            args(&[
                "--script",
                "s.toml",
                "--resume",
                "abc",
                "--transcript",
                "t.jsonl"
            ]),
            Ok(Args {
                script: Some("s.toml".to_owned()),
                options_session_id: Some("abc".to_owned()),
                transcript: Some("t.jsonl".to_owned()),
                ..Args::default()
            })
        );
        assert!(args(&["--check", "--version"]).is_ok_and(|a| a.check && a.version));
    }

    #[test]
    fn bad_arguments_are_rejected() {
        assert_eq!(
            args(&["--script"]),
            Err("--script needs a value".to_owned())
        );
        assert_eq!(
            args(&["--bogus"]),
            Err("unknown argument `--bogus`".to_owned())
        );
        assert!(args(&["--session-id", "a", "--resume", "b"]).is_err());
    }
}
