use proptest::prelude::*;
use tako_core::status::{ResumeStrategy, TranscriptFormat};
use tako_db::repo::{self, cli_adapter::CliAdapter};

use crate::detect::Seen;
use crate::render::{self, AgentArgs, Values};
use crate::resume::{Which, flag_token};
use crate::{Adapter, AdapterError, Detection};

const TOKEN: &str = "0b6f7c1e-2d3a-4b5c-8d9e-0f1a2b3c4d5e";

fn builtins() -> Vec<CliAdapter> {
    let dir = tempfile::tempdir().unwrap();
    let conn = tako_db::open(&dir.path().join("t.db")).unwrap();
    tako_db::seed::seed_builtins(&conn).unwrap();
    repo::list::<CliAdapter>(&conn)
        .unwrap()
        .into_iter()
        .map(|r| r.data)
        .collect()
}

fn builtin(code: &str) -> Adapter {
    let row = builtins().into_iter().find(|r| r.code == code).unwrap();
    Adapter::new(&row).unwrap()
}

fn row(launch: &str, resume: Option<&str>, strategy: ResumeStrategy) -> CliAdapter {
    CliAdapter {
        code: "custom".into(),
        name: "Custom".into(),
        launch_cmd: launch.into(),
        resume_cmd: resume.map(Into::into),
        resume_strategy: strategy,
        resume_pattern: None,
        idle_pattern: r"(?m)^>\s*$".into(),
        permission_pattern: None,
        clear_pattern: None,
        interrupt_keys: None,
        transcript_locator: None,
        transcript_format: TranscriptFormat::PtyOnly,
    }
}

fn fixture(code: &str, name: &str) -> Option<Vec<String>> {
    let path = format!(
        "{}/../../tests/fixtures/cli/{code}/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(path).ok()?;
    Some(text.lines().map(str::to_owned).collect())
}

#[test]
fn every_builtin_adapter_compiles() {
    let rows = builtins();
    assert_eq!(rows.len(), 6);
    for row in &rows {
        Adapter::new(row).unwrap_or_else(|e| panic!("{}: {e}", row.code));
    }
}

#[test]
fn every_builtin_detects_its_recorded_screens() {
    for row in builtins() {
        let code = row.code.as_str();
        let a = Adapter::new(&row).unwrap();
        let look = |name: &str| {
            let screen = fixture(code, name).unwrap_or_else(|| panic!("{code}/{name}"));
            a.detector.look(&screen, &mut Seen::default())
        };
        assert_eq!(look("idle.txt"), Some(Detection::Idle), "{code} idle");
        assert_eq!(look("output.txt"), None, "{code} output");
        assert!(
            matches!(look("permission.txt"), Some(Detection::Permission { .. })),
            "{code} permission"
        );
        if row.clear_pattern.is_some() {
            assert_eq!(look("clear.txt"), Some(Detection::Clear), "{code} clear");
        }
        if row.resume_strategy == ResumeStrategy::Capture {
            let id = a.detector.capture(&fixture(code, "session.txt").unwrap());
            assert!(id.is_some(), "{code} session id");
            let idle = a.detector.capture(&fixture(code, "idle.txt").unwrap());
            assert_eq!(idle, id, "{code} session id on the idle screen");
        }
    }
}

#[test]
fn a_prompt_still_on_screen_is_reported_once() {
    let a = builtin("claude");
    let screen = fixture("claude", "permission.txt").unwrap();
    let mut seen = Seen::default();
    let first = a.detector.look(&screen, &mut seen);
    assert_eq!(
        first,
        Some(Detection::Permission {
            prompt: "│ Do you want to proceed?                             │"
                .trim()
                .into()
        })
    );
    assert_eq!(a.detector.look(&screen, &mut seen), None);
    let clear = fixture("claude", "clear.txt").unwrap();
    assert_eq!(a.detector.look(&clear, &mut seen), Some(Detection::Clear));
    assert_eq!(a.detector.look(&clear, &mut seen), Some(Detection::Idle));
}

#[test]
fn idle_needs_the_prompt_at_the_bottom() {
    let a = builtin("pi");
    let mut screen = fixture("pi", "idle.txt").unwrap();
    screen.extend((0..10).map(|i| format!("output line {i}")));
    assert_eq!(a.detector.look(&screen, &mut Seen::default()), None);
}

#[test]
fn an_unsent_paste_is_told_from_an_answer() {
    let a = builtin("claude");
    let lines = |t: &str| t.lines().map(str::to_owned).collect::<Vec<_>>();
    let before = lines("hello\n> \n─────\n  ? for shortcuts\n");
    let holds = |now: &str| a.detector.holds(&before, &lines(now), "do the last thing");
    assert!(holds("hello\n> first\n  do the last thing\n─────\n"));
    assert!(holds("hello\n> [Pasted text #1 +20 lines]\n─────\n"));
    // Sent: the box is empty again, or the CLI printed something under the text.
    assert!(!holds("> do the last thing\n⏺ On it.\n> \n─────\n"));
    assert!(!holds("> do the last thing\n⏺ On it.\n"));
    assert!(!holds(
        "> do the last thing\n─────\nBash command\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n"
    ));
}

#[test]
fn capture_refuses_an_unsafe_id() {
    let mut r = row("x", Some("x --id {resume_token}"), ResumeStrategy::Capture);
    r.resume_pattern = Some(r"id: (\S+)".into());
    let a = Adapter::new(&r).unwrap();
    assert_eq!(
        a.detector.capture(&["id: abc-1".into()]),
        Some("abc-1".into())
    );
    assert_eq!(a.detector.capture(&["id: --yolo".into()]), None);
    assert_eq!(a.detector.capture(&["id: $(rm)".into()]), None);
}

#[test]
fn capture_needs_a_group_and_patterns_must_compile() {
    let mut r = row("x", None, ResumeStrategy::Capture);
    r.resume_pattern = Some("session".into());
    assert!(matches!(
        Adapter::new(&r),
        Err(AdapterError::NoCaptureGroup)
    ));
    let mut r = row("x", None, ResumeStrategy::None);
    r.idle_pattern = "(".into();
    assert!(matches!(
        Adapter::new(&r),
        Err(AdapterError::Pattern {
            field: "idle_pattern",
            ..
        })
    ));
}

#[test]
fn commands_split_like_words_and_never_like_a_shell() {
    let w = render::words(
        r#"prog 'a b' "c \"d\" \n" e\ f ; $(x) | `y` ~ *"#,
        "launch_cmd",
    )
    .unwrap();
    assert_eq!(
        w,
        [
            "prog",
            "a b",
            r#"c "d" \n"#,
            "e f",
            ";",
            "$(x)",
            "|",
            "`y`",
            "~",
            "*"
        ]
    );
    assert!(matches!(
        render::words("prog 'open", "launch_cmd"),
        Err(AdapterError::UnclosedQuote { .. })
    ));
    assert!(matches!(
        render::words("  ", "launch_cmd"),
        Err(AdapterError::EmptyCommand { .. })
    ));
    assert!(matches!(
        render::words("prog {cwd}", "launch_cmd"),
        Err(AdapterError::UnknownPlaceholder { .. })
    ));
}

#[test]
fn builtin_commands_render_to_argv() {
    let none = AgentArgs::default();
    let claude = builtin("claude");
    let c = claude.command(Some(TOKEN), false, &none).unwrap();
    assert_eq!(c.which, Which::Launch);
    assert_eq!(c.argv, ["claude", "--session-id", TOKEN]);
    let c = claude.command(Some(TOKEN), true, &none).unwrap();
    assert_eq!((c.which, c.needs_recap), (Which::Resume, false));
    assert_eq!(c.argv, ["claude", "--resume", TOKEN]);
    let agent = AgentArgs {
        model: Some("claude-sonnet-4-5".into()),
        extra_args: Some(r#"--add-dir "../shared docs""#.into()),
    };
    let c = claude.command(Some(TOKEN), false, &agent).unwrap();
    assert_eq!(
        c.argv,
        [
            "claude",
            "--session-id",
            TOKEN,
            "--model",
            "claude-sonnet-4-5",
            "--add-dir",
            "../shared docs"
        ]
    );
    let codex = builtin("codex");
    let c = codex.command(None, true, &none).unwrap();
    assert_eq!((c.which, c.needs_recap), (Which::Launch, true));
    assert_eq!(c.argv, ["codex"]);
    let c = codex.command(Some(TOKEN), true, &none).unwrap();
    assert_eq!(c.argv, ["codex", "resume", TOKEN]);
    for code in ["gemini", "opencode", "omp", "pi"] {
        let a = builtin(code);
        assert!(a.command(Some(TOKEN), false, &none).is_ok(), "{code}");
        assert_eq!(
            a.command(Some(TOKEN), true, &none).unwrap().which,
            Which::Resume,
            "{code}"
        );
    }
    assert!(matches!(
        claude.command(None, false, &none),
        Err(AdapterError::MissingValue { .. })
    ));
}

#[test]
fn hostile_values_are_refused_or_stay_one_argument() {
    let claude = builtin("claude");
    let none = AgentArgs::default();
    for bad in [
        "x; rm -rf ~",
        "$(touch pwned)",
        "`id`",
        "a b",
        "--dangerously-skip-permissions",
        "-",
        "it's",
        "\"q\"",
        "",
    ] {
        assert!(
            matches!(
                claude.command(Some(bad), false, &none),
                Err(AdapterError::UnsafeValue { .. })
            ),
            "{bad:?}"
        );
    }
    let agent = AgentArgs {
        model: Some("-p".into()),
        extra_args: None,
    };
    assert!(matches!(
        claude.command(Some(TOKEN), false, &agent),
        Err(AdapterError::UnsafeValue { name: "model", .. })
    ));
    let agent = AgentArgs {
        model: None,
        extra_args: Some(r#"--x '$(touch pwned); rm' "a;b" {resume_token}"#.into()),
    };
    assert!(matches!(
        claude.command(Some(TOKEN), false, &agent),
        Err(AdapterError::UnknownPlaceholder {
            field: "extra_args",
            ..
        })
    ));
    let agent = AgentArgs {
        model: None,
        extra_args: Some(r#"--x '$(touch pwned); rm' "a;b""#.into()),
    };
    let c = claude.command(Some(TOKEN), false, &agent).unwrap();
    assert_eq!(&c.argv[3..], ["--x", "$(touch pwned); rm", "a;b"]);
}

proptest! {
    #[test]
    fn any_accepted_token_is_exactly_one_argument(token in "\\PC{0,40}") {
        let w = render::words("prog --id={resume_token} tail", "launch_cmd").unwrap();
        let values = Values { resume_token: Some(token.clone()), model: None };
        match render::argv(&w, "launch_cmd", &values, &AgentArgs::default()) {
            Ok(argv) => {
                prop_assert_eq!(argv.len(), 3);
                prop_assert_eq!(&argv[1], &format!("--id={token}"));
                prop_assert!(!token.starts_with('-'));
            }
            Err(e) => {
                let unsafe_value = matches!(e, AdapterError::UnsafeValue { .. });
                prop_assert!(unsafe_value);
            }
        }
    }
}

#[test]
fn strategy_none_always_launches() {
    let a = Adapter::new(&row("agent", Some("agent --again"), ResumeStrategy::None)).unwrap();
    let c = a.command(Some(TOKEN), true, &AgentArgs::default()).unwrap();
    assert_eq!((c.which, c.needs_recap), (Which::Launch, true));
    assert!(!a.picks_token());
    assert!(builtin("claude").picks_token());
}

#[test]
fn flag_tokens_are_v4_uuids() {
    let t = flag_token([0xff; 16]);
    assert_eq!(t, "ffffffff-ffff-4fff-bfff-ffffffffffff");
    assert!(render::check_token(&t).is_ok());
    assert_eq!(flag_token([0; 16]), "00000000-0000-4000-8000-000000000000");
}

#[test]
fn interrupt_keys_turn_into_bytes() {
    assert_eq!(render::keys("Esc").unwrap(), [0x1b]);
    assert_eq!(
        render::keys("Ctrl-C, esc ^d C-a ctrl+z").unwrap(),
        [3, 0x1b, 4, 1, 26]
    );
    assert_eq!(
        render::keys("Enter Tab Space Backspace").unwrap(),
        b"\r\t \x7f"
    );
    assert!(matches!(
        render::keys("Hyper-X"),
        Err(AdapterError::UnknownKey(_))
    ));
    assert!(matches!(
        render::keys("Ctrl-1"),
        Err(AdapterError::UnknownKey(_))
    ));
    assert_eq!(builtin("codex").interrupt, [0x1b]);
}

#[test]
fn every_variable_is_always_set() {
    let vars = render::Env::default().vars();
    assert_eq!(vars.len(), render::var::ALL.len() - 3);
    for (name, _) in vars {
        assert!(render::var::ALL.contains(&name));
    }
}
