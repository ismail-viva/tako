//! Spawns the fake agent as a child process and checks every script action,
//! its output and its exit code. Runs on macOS, Linux and Windows.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use tako_testkit::{DEFAULT_TIMEOUT, TempDir, TestProcess, TestkitError, temp_dir, write_file};

type Result<T = ()> = std::result::Result<T, TestkitError>;

const AGENT: &str = env!("CARGO_BIN_EXE_tako-fake-agent");

/// A script written to a temp dir, ready to run.
struct Fixture {
    dir: TempDir,
    script: PathBuf,
}

fn write_script(script: &str) -> Result<Fixture> {
    let dir = temp_dir()?;
    let path = dir.path().join("script.toml");
    write_file(&path, script)?;
    Ok(Fixture { dir, script: path })
}

fn spawn(fixture: &Fixture, extra: &[&str]) -> Result<TestProcess> {
    TestProcess::spawn(
        Command::new(AGENT)
            .arg("--script")
            .arg(&fixture.script)
            .args(extra)
            .current_dir(fixture.dir.path()),
    )
}

/// TOML string literal for a path (literal strings keep Windows backslashes).
fn toml_path(path: &Path) -> String {
    format!("'{}'", path.display())
}

#[test]
fn prints_and_exits_zero_when_the_script_ends() -> Result {
    let fixture = write_script(
        "[[step]]\naction = \"print\"\ntext = \"hello\"\n\
         [[step]]\naction = \"print\"\ntext = \"oops\"\nstderr = true\n",
    )?;
    let mut agent = spawn(&fixture, &[])?;
    let status = agent.wait_for_exit(DEFAULT_TIMEOUT)?;
    assert_eq!(status.code(), Some(0));
    assert_eq!(agent.stdout().replace("\r\n", "\n"), "hello\n");
    assert_eq!(agent.stderr().replace("\r\n", "\n"), "oops\n");
    Ok(())
}

#[test]
fn shows_the_idle_prompt_and_waits_for_input() -> Result {
    let fixture = write_script(
        "[agent]\nidle_prompt = \"fake> \"\n\
         [[step]]\naction = \"idle\"\n\
         [[step]]\naction = \"wait_input\"\nexpect = \"export the csv\"\n\
         [[step]]\naction = \"print\"\ntext = \"working on: {input}\"\n\
         [[step]]\naction = \"idle\"\n\
         [[step]]\naction = \"wait_input\"\n",
    )?;
    let mut agent = spawn(&fixture, &[])?;
    // The prompt has no newline and must show before any input arrives.
    agent.wait_for_stdout("fake> ", DEFAULT_TIMEOUT)?;
    agent.send_line("export the csv")?;
    agent.wait_for_stdout("working on: export the csv\nfake> ", DEFAULT_TIMEOUT)?;
    agent.send_line("done")?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(0));
    Ok(())
}

#[test]
fn permission_prompt_waits_for_an_answer() -> Result {
    let script = "[[step]]\naction = \"permission\"\ntool = \"Bash\"\ndetail = \"cargo test\"\n\
                  [[step]]\naction = \"permission\"\ntool = \"Edit\"\ndetail = \"src/main.rs\"\n\
                  on_deny = \"exit\"\n\
                  [[step]]\naction = \"print\"\ntext = \"unreachable\"\n";
    let fixture = write_script(script)?;
    let mut agent = spawn(&fixture, &[])?;
    agent.wait_for_stdout(
        "Allow Bash: cargo test\nDo you want to proceed? (y/n) ",
        DEFAULT_TIMEOUT,
    )?;
    agent.send_line("y")?;
    agent.wait_for_stdout("Allowed.\nAllow Edit: src/main.rs", DEFAULT_TIMEOUT)?;
    agent.send_line("n")?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(1));
    let out = agent.stdout();
    assert!(out.ends_with("Denied.\n"), "{out}");
    assert!(!out.contains("unreachable"));
    Ok(())
}

#[test]
fn runs_a_command_from_argv_without_a_shell() -> Result {
    let dir = temp_dir()?;
    // Arguments with shell metacharacters reach the program untouched.
    let script = format!(
        "[[step]]\naction = \"run\"\nargv = [{agent}, \"--version\"]\nexpect_code = 0\n\
         [[step]]\naction = \"run\"\nargv = [\"git\", \"hash-object\", {file}]\ncwd = {cwd}\n\
         expect_code = 0\n",
        agent = toml_path(Path::new(AGENT)),
        file = "'a file; echo $HOME & dir.txt'",
        cwd = toml_path(dir.path()),
    );
    write_file(&dir.path().join("a file; echo $HOME & dir.txt"), "hello\n")?;
    let fixture = write_script(&script)?;
    let mut agent = spawn(&fixture, &[])?;
    assert_eq!(
        agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(),
        Some(0),
        "{}",
        agent.stderr()
    );
    let out = agent.stdout();
    assert!(
        out.contains(concat!("tako-fake-agent ", env!("CARGO_PKG_VERSION"))),
        "{out}"
    );
    // `printf 'hello\n' | git hash-object --stdin`
    assert!(
        out.contains("ce013625030ba8dba906f756967f9e9ca394464a"),
        "{out}"
    );
    Ok(())
}

#[test]
fn a_command_with_the_wrong_exit_code_fails_the_step() -> Result {
    let fixture = write_script(
        "[[step]]\naction = \"run\"\nargv = [\"git\", \"no-such-command\"]\nexpect_code = 0\n",
    )?;
    let mut agent = spawn(&fixture, &[])?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(3));
    assert!(agent.stderr().contains("expected 0"), "{}", agent.stderr());
    Ok(())
}

#[test]
fn prints_the_session_id_given_by_flag_for_capture() -> Result {
    let fixture = write_script("[[step]]\naction = \"session_id\"\n")?;
    let mut agent = spawn(&fixture, &["--session-id", "abc-123"])?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(0));
    assert_eq!(agent.stdout().trim_end(), "Session ID: abc-123");

    let mut resumed = spawn(&fixture, &["--resume", "abc-123"])?;
    assert_eq!(resumed.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(0));
    assert_eq!(resumed.stdout().trim_end(), "Session ID: abc-123");
    Ok(())
}

#[test]
fn generates_a_session_id_when_none_is_given() -> Result {
    let fixture = write_script("[[step]]\naction = \"session_id\"\n")?;
    let mut first = spawn(&fixture, &[])?;
    let mut second = spawn(&fixture, &[])?;
    first.wait_for_exit(DEFAULT_TIMEOUT)?;
    second.wait_for_exit(DEFAULT_TIMEOUT)?;
    let id = |out: String| out.trim_end().trim_start_matches("Session ID: ").to_owned();
    let (a, b) = (id(first.stdout()), id(second.stdout()));
    assert_eq!(a.len(), 36, "{a}");
    assert_ne!(a, b);
    Ok(())
}

#[test]
fn writes_claude_jsonl_transcripts_and_starts_a_new_one_on_clear() -> Result {
    let fixture = write_script(
        r#"
        [[step]]
        action = "transcript"
        kind = "user"
        text = "export the csv"
        [[step]]
        action = "transcript"
        kind = "tool_use"
        tool = "Bash"
        input = { command = "cargo test" }
        tokens = 9
        [[step]]
        action = "transcript"
        kind = "tool_result"
        text = "ok"
        [[step]]
        action = "transcript"
        kind = "assistant"
        text = "Done."
        [[step]]
        action = "clear"
        [[step]]
        action = "session_id"
        [[step]]
        action = "transcript"
        kind = "user"
        text = "next"
        "#,
    )?;
    let template = fixture
        .dir
        .path()
        .join("transcripts")
        .join("{session_id}.jsonl");
    let template = template.display().to_string();
    let mut agent = spawn(
        &fixture,
        &["--session-id", "first", "--transcript", &template],
    )?;
    assert_eq!(
        agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(),
        Some(0),
        "{}",
        agent.stderr()
    );

    let first = std::fs::read_to_string(fixture.dir.path().join("transcripts/first.jsonl"))
        .map_err(|source| TestkitError::Io {
            context: "reading the first transcript".to_owned(),
            source,
        })?;
    let kinds: Vec<&str> = first
        .lines()
        .map(|line| {
            assert!(line.starts_with('{') && line.ends_with('}'), "{line}");
            if line.contains(r#""type":"tool_use""#) {
                "tool_use"
            } else if line.contains(r#""type":"tool_result""#) {
                "tool_result"
            } else if line.contains(r#""type":"assistant""#) {
                "assistant"
            } else {
                "user"
            }
        })
        .collect();
    assert_eq!(kinds, ["user", "tool_use", "tool_result", "assistant"]);
    assert!(first.contains(r#""sessionId":"first""#));
    assert!(
        first.contains(r#""input":{"command":"cargo test"}"#),
        "{first}"
    );

    let out = agent.stdout();
    let new_id = out
        .lines()
        .find_map(|line| line.strip_prefix("Session ID: "))
        .unwrap_or_default()
        .trim()
        .to_owned();
    assert!(out.contains(&format!("Conversation cleared. New session: {new_id}")));
    let second_path = fixture
        .dir
        .path()
        .join(format!("transcripts/{new_id}.jsonl"));
    let second = tako_testkit::wait_for_file(&second_path, DEFAULT_TIMEOUT)?;
    assert_eq!(second.lines().count(), 1);
    assert!(second.contains(&format!(r#""sessionId":"{new_id}""#)));
    Ok(())
}

#[test]
fn exits_with_the_scripted_code() -> Result {
    for code in [0, 7, 42] {
        let fixture = write_script(&format!("[[step]]\naction = \"exit\"\ncode = {code}\n"))?;
        let mut agent = spawn(&fixture, &[])?;
        assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(code));
    }
    Ok(())
}

#[test]
fn crashes_abnormally() -> Result {
    let fixture = write_script(
        "[[step]]\naction = \"print\"\ntext = \"before\"\n\
         [[step]]\naction = \"crash\"\nmessage = \"panic: out of tokens\"\n\
         [[step]]\naction = \"print\"\ntext = \"after\"\n",
    )?;
    let mut agent = spawn(&fixture, &[])?;
    let status = agent.wait_for_exit(DEFAULT_TIMEOUT)?;
    assert!(!status.success());
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(6), "{status}"); // SIGABRT
    }
    #[cfg(windows)]
    assert!(
        status
            .code()
            .is_some_and(|code| code != 0 && code != 1 && code != 2)
    );
    assert!(agent.stdout().contains("before"));
    assert!(!agent.stdout().contains("after"));
    assert!(agent.stderr().contains("panic: out of tokens"));
    Ok(())
}

#[test]
fn closed_stdin_and_timeouts_end_a_wait() -> Result {
    let fixture = write_script("[[step]]\naction = \"wait_input\"\n")?;
    let mut agent = spawn(&fixture, &[])?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(4));

    let fixture = write_script("[[step]]\naction = \"wait_input\"\ntimeout_ms = 100\n")?;
    let mut agent = spawn(&fixture, &[])?;
    // Keep stdin open: the agent must give up by itself.
    agent.wait_for_stderr("no input within 100 ms", DEFAULT_TIMEOUT)?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(5));
    Ok(())
}

#[test]
fn a_hung_agent_is_killed_by_the_testkit_timeout() -> Result {
    let fixture = write_script("[[step]]\naction = \"sleep\"\nms = 60000\n")?;
    let mut agent = spawn(&fixture, &[])?;
    let err = agent.wait_for_exit(Duration::from_millis(300)).unwrap_err();
    assert!(matches!(err, TestkitError::Timeout { .. }), "{err}");
    Ok(())
}

#[test]
fn bad_scripts_and_arguments_exit_with_code_2() -> Result {
    let fixture = write_script("[[step]]\naction = \"dance\"\n")?;
    let mut agent = spawn(&fixture, &[])?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(2));
    assert!(agent.stderr().contains("dance"));

    let fixture = write_script("")?;
    let mut agent = spawn(&fixture, &["--bogus"])?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(2));
    assert!(agent.stderr().contains("unknown argument `--bogus`"));

    let mut agent = TestProcess::spawn(&mut Command::new(AGENT))?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(2));
    Ok(())
}

#[test]
fn check_validates_without_running() -> Result {
    let fixture = write_script("[[step]]\naction = \"exit\"\ncode = 9\n")?;
    let mut agent = spawn(&fixture, &["--check"])?;
    assert_eq!(agent.wait_for_exit(DEFAULT_TIMEOUT)?.code(), Some(0));
    assert!(agent.stdout().contains("ok, 1 steps"));
    Ok(())
}
