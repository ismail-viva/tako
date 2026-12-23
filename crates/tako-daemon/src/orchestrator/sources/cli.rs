//! Runs a source's CLI (`gh`, `glab`, `curl`) with argv, never a shell.

use std::io::{Read as _, Write as _};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};

/// How long a source's CLI may take. A sync pages through every changed issue, so the limit is
/// generous; without one a `gh` or `curl` that hangs (no network, a prompt) would hold its
/// caller for good.
const LIMIT: Duration = Duration::from_secs(120);

/// Runs `program` with `args`, writing `input` to its standard input, and answers its output.
/// `hint` says how to install it when it can't be run.
///
/// # Errors
///
/// The program can't be run, exits with an error (its stderr, never its input, is quoted) or
/// takes too long (it is killed).
pub(super) fn run(
    program: &str,
    hint: &str,
    args: &[String],
    input: Option<&str>,
) -> Result<String> {
    run_within(LIMIT, program, hint, args, input)
}

fn run_within(
    limit: Duration,
    program: &str,
    hint: &str,
    args: &[String],
    input: Option<&str>,
) -> Result<String> {
    let mut cmd = Command::new(program);
    tako_git::hide_own_vars(&mut cmd);
    let mut child = cmd
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| anyhow!("can't run {program} ({hint}): {e}"))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(text.as_bytes())?;
    }
    // Both pipes are read as they fill, so a long answer can't block the program.
    let reader = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ended = pipe.read_to_end(&mut out);
            }
            out
        })
    };
    let stdout = reader(child.stdout.take().map(|p| Box::new(p) as _));
    let stderr = reader(child.stderr.take().map(|p| Box::new(p) as _));
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _gone = child.kill();
            let _reaped = child.wait();
            bail!(
                "{program} {} took more than {} s and was stopped",
                args.first().map_or("", String::as_str),
                limit.as_secs()
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    if !status.success() {
        bail!(
            "{program} {} failed: {}",
            args.first().map_or("", String::as_str),
            String::from_utf8_lossy(&stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

/// A token from the environment variable `config.token_env` (default `default`), which must
/// start with `TAKO_`, so a source can't send any other secret of the daemon's environment.
///
/// # Errors
///
/// A bad name, or the variable isn't set.
pub(super) fn token(config: &serde_json::Value, default: &str) -> Result<String> {
    let name = token_env(config, default)?;
    match std::env::var(&name) {
        Ok(t) if !t.trim().is_empty() => Ok(t.trim().to_owned()),
        _ => bail!("set the token in the environment variable {name} before starting takod"),
    }
}

/// The token variable's name, checked.
///
/// # Errors
///
/// A name that isn't `TAKO_` and capitals, digits or underscores.
pub(super) fn token_env(config: &serde_json::Value, default: &str) -> Result<String> {
    let name = config["token_env"].as_str().unwrap_or(default);
    let ok = name.len() > 5
        && name.starts_with("TAKO_")
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if ok {
        Ok(name.to_owned())
    } else {
        bail!("token_env is the name of a TAKO_ environment variable, like {default}, not {name:?}")
    }
}

/// One HTTPS request through `curl --config -`: the URL, headers (the token among them) and
/// body all go on curl's standard input, so none shows in a process list.
///
/// # Errors
///
/// A field that can't be quoted, or curl failed (an HTTP error status included).
pub(super) fn curl(
    method: &str,
    url: &str,
    headers: &[String],
    body: Option<&str>,
) -> Result<String> {
    let mut config = format!(
        "silent\nshow-error\nfail\nmax-time = 60\nrequest = {}\nurl = {}\n",
        quote(method)?,
        quote(url)?
    );
    for h in headers {
        config.push_str(&format!("header = {}\n", quote(h)?));
    }
    if let Some(b) = body {
        config.push_str(&format!("data-binary = {}\n", quote(b)?));
    }
    run(
        "curl",
        "curl ships with macOS, Windows and most Linux systems",
        // -q first: no ~/.curlrc, which could turn on verbose output and print the headers.
        &["-q".into(), "--config".into(), "-".into()],
        Some(&config),
    )
}

/// Quotes `s` for a curl config file.
fn quote(s: &str) -> Result<String> {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => bail!("a request field holds a control character"),
            c => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}

/// Percent-encodes `s` for one URL query value or path segment.
pub(super) fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that hangs is killed at the limit, and one that answers in time is read.
    #[cfg(unix)]
    #[test]
    fn a_hung_program_is_stopped_at_the_limit() {
        let started = Instant::now();
        let hung = run_within(
            Duration::from_millis(200),
            "sleep",
            "",
            &["30".into()],
            None,
        );
        let said = hung.unwrap_err().to_string();
        assert!(said.contains("took more than"), "{said}");
        assert!(started.elapsed() < Duration::from_secs(10));
        let echoed = run_within(Duration::from_secs(10), "cat", "", &[], Some("hello"));
        assert_eq!(echoed.unwrap(), "hello");
        let failed = run_within(Duration::from_secs(10), "false", "", &[], None);
        assert!(failed.unwrap_err().to_string().contains("failed"));
    }

    #[test]
    fn config_fields_are_quoted_and_control_characters_refused() {
        assert_eq!(quote("a \"b\" \\c\nd").unwrap(), r#""a \"b\" \\c\nd""#);
        assert!(quote("a\u{1}b").is_err());
        assert_eq!(encode("acme/shop web"), "acme%2Fshop%20web");
    }

    #[test]
    fn only_tako_variables_hold_tokens() {
        let d = "TAKO_SLACK_TOKEN";
        assert_eq!(token_env(&serde_json::json!({}), d).unwrap(), d);
        assert!(
            token_env(
                &serde_json::json!({"token_env": "AWS_SECRET_ACCESS_KEY"}),
                d
            )
            .is_err()
        );
        assert!(token_env(&serde_json::json!({"token_env": "TAKO_"}), d).is_err());
        assert!(token_env(&serde_json::json!({"token_env": "TAKO_x"}), d).is_err());
    }
}
