//! Running the editor for a text field: which editor and which terminal, the file it edits, and
//! waiting until it closes.
//!
//! An editor with its own window (VS Code, Zed) is started with its wait flag and waited for. A
//! terminal editor (Neovim, Helix) needs a terminal window, and many terminals hand the window
//! to a running process and return at once, so the terminal runs `tako-app --edit-in-terminal
//! <folder>` instead: it runs the editor, writes how it ended to a file next to the text, and
//! holds a lock on that file while it lives, so a closed window is noticed too.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, TryLockError};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// The argument that makes `tako-app` run the editor inside a terminal.
pub(crate) const HELPER_ARG: &str = "--edit-in-terminal";
/// The editor's argv, for the helper.
const ARGV: &str = "argv.json";
/// How the helper's editor is doing.
const STATE: &str = "state";
const STARTED: &str = "started";
const DONE: &str = "done ";
const FAILED: &str = "failed ";

/// How often the waiting thread looks.
const LOOK_EVERY: Duration = Duration::from_millis(60);
/// How long after the terminal has returned its window may take to start the editor.
const START_WITHIN: Duration = Duration::from_secs(10);
/// An editor back sooner than this, with nothing changed, went to the background.
const AT_ONCE: Duration = Duration::from_millis(400);

/// Editors with a window of their own, and the flag that makes each wait until the file is
/// closed (none needed when empty). Any other editor runs in a terminal.
const WINDOWED: &[(&str, &str)] = &[
    ("code", "--wait"),
    ("code-insiders", "--wait"),
    ("codium", "--wait"),
    ("vscodium", "--wait"),
    ("cursor", "--wait"),
    ("windsurf", "--wait"),
    ("zed", "--wait"),
    ("zeditor", "--wait"),
    ("subl", "--wait"),
    ("sublime_text", "--wait"),
    ("idea", "--wait"),
    ("pycharm", "--wait"),
    ("rustrover", "--wait"),
    ("webstorm", "--wait"),
    ("goland", "--wait"),
    ("clion", "--wait"),
    ("mate", "--wait"),
    ("bbedit", "--wait"),
    ("gedit", "--wait"),
    ("xed", "--wait"),
    ("gnome-text-editor", "--standalone"),
    ("kate", "--block"),
    ("kwrite", ""),
    ("mousepad", "--disable-server"),
    ("gvim", "-f"),
    ("mvim", "-f"),
    ("neovide", "--no-fork"),
    ("notepad", ""),
    ("notepad++", "-multiInst"),
];

/// Tried in order when no variable names an editor.
const FALLBACK: &[&str] = &[
    "zed", "zeditor", "cursor", "code", "subl", "nvim", "vim", "nano", "vi", "notepad",
];

/// Terminals on Linux after `$TERMINAL`, and what goes between each and the command it runs.
const TERMINALS: &[(&str, &[&str])] = &[
    ("xdg-terminal-exec", &[]),
    ("ghostty", &["-e"]),
    ("kitty", &[]),
    ("alacritty", &["-e"]),
    ("foot", &[]),
    ("wezterm", &["start", "--always-new-process", "--"]),
    ("konsole", &["-e"]),
    ("ptyxis", &["--"]),
    ("gnome-terminal", &["--"]),
    ("xfce4-terminal", &["-x"]),
    ("x-terminal-emulator", &["-e"]),
    ("xterm", &["-e"]),
];

/// What the choice of editor reads, so tests can set it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Env {
    /// `$EDITOR`, `$VISUAL` and `$TAKO_EDITOR`, in that order.
    pub(crate) editors: [Option<String>; 3],
    /// `$TERMINAL`.
    pub(crate) terminal: Option<String>,
    /// `$PATH`.
    pub(crate) path: Option<OsString>,
}

impl Env {
    /// This process's own.
    pub(crate) fn read() -> Self {
        let var = |name| std::env::var(name).ok();
        Self {
            editors: [var("EDITOR"), var("VISUAL"), var("TAKO_EDITOR")],
            terminal: var("TERMINAL"),
            path: search_path(std::env::var_os("PATH")),
        }
    }
}

/// `$PATH`, on macOS with Homebrew's folders: an app started from the Dock doesn't have them.
fn search_path(path: Option<OsString>) -> Option<OsString> {
    if !cfg!(target_os = "macos") {
        return path;
    }
    let mut dirs: Vec<PathBuf> = path
        .as_deref()
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    for more in ["/opt/homebrew/bin", "/usr/local/bin"] {
        if !dirs.iter().any(|d| d == Path::new(more)) {
            dirs.push(more.into());
        }
    }
    std::env::join_paths(dirs).ok().or(path)
}

/// The editor to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Editor {
    /// Its name, as shown (`nvim`).
    pub(crate) name: String,
    /// The program and its arguments, before the file.
    argv: Vec<String>,
    /// The terminal's argv before the command, for an editor that needs one. Empty where the
    /// system opens a terminal by itself (macOS, Windows).
    terminal: Option<Vec<String>>,
}

/// Splits a command into words; single or double quotes keep spaces in one.
fn words(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in command.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => out.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word);
    out
}

/// `program`'s file: itself when it is a path, else the first on `path`.
pub(crate) fn find_program(program: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    let in_dir = |dir: &Path| {
        exts.iter()
            .map(|x| dir.join(format!("{program}{x}")))
            // On Windows a file with no extension is a script for another shell.
            .find(|p| p.is_file() && (!cfg!(windows) || p.extension().is_some()))
    };
    if Path::new(program).components().count() > 1 {
        return in_dir(Path::new(""));
    }
    std::env::split_paths(path?).find_map(|d| in_dir(&d))
}

/// The program's name without its folder and extension.
fn stem(program: &str) -> String {
    let file = Path::new(program)
        .file_name()
        .map_or_else(|| program.to_owned(), |s| s.to_string_lossy().into_owned());
    let low = file.to_lowercase();
    [".exe", ".cmd", ".bat"]
        .iter()
        .find_map(|x| low.strip_suffix(x))
        .map_or(low.clone(), str::to_owned)
}

/// The editor for text fields: `$EDITOR`, else `$VISUAL`, else `$TAKO_EDITOR`, else the first
/// known one installed.
///
/// # Errors
///
/// What to tell the person when there is none, it isn't installed, or it needs a terminal and
/// none is found.
pub(crate) fn choose(env: &Env) -> Result<Editor, String> {
    let path = env.path.as_deref();
    let named = env.editors.iter().flatten().map(|c| words(c));
    let mut argv = match named.into_iter().find(|w| !w.is_empty()) {
        Some(argv) => argv,
        None => FALLBACK
            .iter()
            .find(|p| find_program(p, path).is_some())
            .map(|p| vec![(*p).to_owned()])
            .ok_or("No editor found: set $EDITOR, for example to nvim or code")?,
    };
    let name = stem(&argv[0]);
    let program = find_program(&argv[0], path)
        .ok_or_else(|| format!("Can't find {name}: check $EDITOR and your PATH"))?;
    argv[0] = program.to_string_lossy().into_owned();
    if let Some((_, wait)) = WINDOWED.iter().find(|(n, _)| *n == name) {
        let has = |flag: &str| argv.iter().any(|a| a == flag);
        // `-w` is the short form of `--wait` in every editor that has it.
        if !wait.is_empty() && !has(wait) && !(*wait == "--wait" && has("-w")) {
            argv.insert(1, (*wait).to_owned());
        }
        return Ok(Editor {
            name,
            argv,
            terminal: None,
        });
    }
    let terminal = if cfg!(any(target_os = "macos", windows)) {
        Vec::new()
    } else {
        terminal(env)
            .ok_or_else(|| format!("{name} needs a terminal and none was found: set $TERMINAL"))?
    };
    Ok(Editor {
        name,
        argv,
        terminal: Some(terminal),
    })
}

/// The terminal's argv, up to the command it runs.
fn terminal(env: &Env) -> Option<Vec<String>> {
    let path = env.path.as_deref();
    let full = |mut argv: Vec<String>, before: &[&str]| {
        argv[0] = find_program(&argv[0], path)?.to_string_lossy().into_owned();
        argv.extend(before.iter().map(|s| (*s).to_owned()));
        Some(argv)
    };
    let own = env.terminal.as_deref().map(words).filter(|w| !w.is_empty());
    own.and_then(|argv| {
        let name = stem(&argv[0]);
        let before = TERMINALS
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(&["-e"][..], |(_, b)| b);
        full(argv, before)
    })
    .or_else(|| {
        TERMINALS
            .iter()
            .find_map(|(n, before)| full(vec![(*n).to_owned()], before))
    })
}

/// How an edit ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The editor closed; this is the file's text, ready for the field.
    Text(String),
    /// It closed and the text is as it was.
    Same,
    /// It couldn't run or its text couldn't be read; the field stays as it is.
    Failed(String),
}

/// `edited` as the field's text: `\n` line ends, no byte order mark, and without the line end
/// editors put after the last line when `original` had none. A one-line field gets spaces for
/// line breaks and tabs.
fn field_text(original: &str, edited: &str, multiline: bool) -> String {
    let text = edited.strip_prefix('\u{feff}').unwrap_or(edited);
    let text = text.replace("\r\n", "\n");
    if !multiline {
        return text.trim_end_matches('\n').replace(['\n', '\t'], " ");
    }
    match text.strip_suffix('\n') {
        Some(cut) if !original.ends_with('\n') => cut.to_owned(),
        _ => text,
    }
}

#[cfg(unix)]
fn make_private(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    fs::DirBuilder::new().mode(0o700).create(dir)
}

/// On Windows the temporary folder is the user's own.
#[cfg(not(unix))]
fn make_private(dir: &Path) -> std::io::Result<()> {
    fs::create_dir(dir)
}

/// A new folder only this user can read.
fn new_folder() -> std::io::Result<PathBuf> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let base = std::env::temp_dir();
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!("tako-edit-{}-{n}", std::process::id()));
        match make_private(&dir) {
            Ok(()) => return Ok(dir),
            // Left by an earlier Tako with the same process id.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 10_000 => {}
            Err(e) => return Err(e),
        }
    }
}

/// Opens `text` in `editor` as a file called `file` and waits until it closes. Blocks, so it
/// runs on a thread of its own. The file is deleted afterwards, unless it may hold text that
/// didn't get back: then the message says where it is.
pub(crate) fn edit(editor: &Editor, file: &str, text: &str, multiline: bool) -> Outcome {
    let dir = match new_folder() {
        Ok(dir) => dir,
        Err(e) => return Outcome::Failed(format!("Can't make a file for {}: {e}", editor.name)),
    };
    let path = dir.join(file);
    let mut on_disk = text.to_owned();
    if !text.is_empty() && !text.ends_with('\n') {
        on_disk.push('\n');
    }
    let started = Instant::now();
    let ran = fs::write(&path, &on_disk)
        .map_err(|e| format!("Can't write the text for {}: {e}", editor.name))
        .and_then(|()| run(editor, &dir, &path));
    let read = fs::read(&path);
    let changed = read.as_ref().is_ok_and(|b| b != on_disk.as_bytes());
    let kept = |why: String| format!("{why}. What you saved is in {}", path.display());
    let (outcome, keep) = match (ran, read.map(String::from_utf8)) {
        (Err(why), _) if changed => (Outcome::Failed(kept(why)), true),
        (Err(why), _) => (Outcome::Failed(why), false),
        (Ok(()), Ok(Ok(_))) if !changed && started.elapsed() < AT_ONCE => (
            Outcome::Failed(format!(
                "{0} returned at once. If it opens in the background, add its wait flag to \
                 $EDITOR. The text is in {1}",
                editor.name,
                path.display()
            )),
            true,
        ),
        (Ok(()), Ok(Ok(edited))) => {
            let edited = field_text(text, &edited, multiline);
            let same = !changed || edited == text;
            let outcome = if same {
                Outcome::Same
            } else {
                Outcome::Text(edited)
            };
            (outcome, false)
        }
        (Ok(()), Ok(Err(_))) => (
            Outcome::Failed(kept(format!("{} didn't save plain text", editor.name))),
            true,
        ),
        (Ok(()), Err(e)) => {
            // Something else there may be the text under another name.
            let empty = fs::remove_dir(&dir).is_ok();
            let why = format!("Can't read the text back: {e}");
            (Outcome::Failed(why), !empty)
        }
    };
    if !keep
        && dir.exists()
        && let Err(e) = fs::remove_dir_all(&dir)
    {
        tracing::warn!(%e, "can't delete the edited text's folder");
    }
    outcome
}

/// Runs the editor on `path` until it closes.
fn run(editor: &Editor, dir: &Path, path: &Path) -> Result<(), String> {
    let mut argv = editor.argv.clone();
    argv.push(path.to_string_lossy().into_owned());
    let cant = |e: std::io::Error| format!("Can't start {}: {e}", editor.name);
    let Some(terminal) = &editor.terminal else {
        let status = quiet(&argv).spawn().and_then(|mut c| c.wait());
        return ended(&editor.name, status.map_err(cant)?.code());
    };
    if cfg!(windows) {
        let status = in_new_console(&argv).spawn().and_then(|mut c| c.wait());
        return ended(&editor.name, status.map_err(cant)?.code());
    }
    let ask = serde_json::to_vec(&argv).map_err(|e| e.to_string())?;
    fs::write(dir.join(ARGV), ask).map_err(cant)?;
    let exe = std::env::current_exe().map_err(cant)?;
    let command = if cfg!(target_os = "macos") {
        let script = dir.join("edit.command");
        write_script(&script, &exe, dir).map_err(cant)?;
        vec![
            "/usr/bin/open".into(),
            "-a".into(),
            "Terminal".into(),
            script.to_string_lossy().into_owned(),
        ]
    } else {
        let mut command = terminal.clone();
        command.extend([
            exe.to_string_lossy().into_owned(),
            HELPER_ARG.to_owned(),
            dir.to_string_lossy().into_owned(),
        ]);
        command
    };
    let shown = stem(&command[0]);
    let mut child = quiet(&command)
        .spawn()
        .map_err(|e| format!("Can't start the terminal {shown}: {e}"))?;
    let ran = wait_for_helper(&editor.name, &mut child, dir);
    // The window closes by itself; reaped without waiting for it here.
    std::thread::spawn(move || child.wait());
    ran
}

/// The command with no terminal of its own to read or write.
fn quiet(argv: &[String]) -> Command {
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        // `code.cmd` would flash a console window.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut c, CREATE_NO_WINDOW);
    }
    c
}

/// The command in a console window of its own (Windows).
fn in_new_console(argv: &[String]) -> Command {
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..]);
    #[cfg(windows)]
    {
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        std::os::windows::process::CommandExt::creation_flags(&mut c, CREATE_NEW_CONSOLE);
    }
    c
}

/// A script Terminal runs on macOS, where a terminal takes no command to run.
fn write_script(script: &Path, exe: &Path, dir: &Path) -> std::io::Result<()> {
    let quoted = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', r"'\''"));
    fs::write(
        script,
        format!(
            "#!/bin/sh\nexec {} {HELPER_ARG} {}\n",
            quoted(exe),
            quoted(dir)
        ),
    )?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(script, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// How an editor that has closed ended: one that reports an error (`:cq`) leaves the field alone.
fn ended(name: &str, code: Option<i32>) -> Result<(), String> {
    match code {
        Some(0) => Ok(()),
        Some(code) => Err(format!(
            "{name} closed with error {code}; the text is unchanged"
        )),
        None => Err(format!("{name} was stopped; the text is unchanged")),
    }
}

fn state(dir: &Path) -> String {
    fs::read_to_string(dir.join(STATE)).unwrap_or_default()
}

/// Whether the helper that wrote `dir`'s state is gone: it holds the file's lock while it lives.
fn helper_gone(dir: &Path) -> bool {
    match File::open(dir.join(STATE)).map(|f| f.try_lock()) {
        Ok(Ok(())) => true,
        Ok(Err(TryLockError::WouldBlock)) => false,
        // No locks on this file system: trust what the helper writes.
        Ok(Err(TryLockError::Error(_))) | Err(_) => false,
    }
}

/// Waits for the helper in the terminal to say how the editor ended.
fn wait_for_helper(name: &str, terminal: &mut Child, dir: &Path) -> Result<(), String> {
    let mut closed: Option<Instant> = None;
    loop {
        std::thread::sleep(LOOK_EVERY);
        let mut now = state(dir);
        if now == STARTED {
            if !helper_gone(dir) {
                continue;
            }
            // It may have finished between the two looks.
            now = state(dir);
            if now == STARTED {
                // The window was closed: what was saved by then counts.
                return Ok(());
            }
        }
        if let Some(code) = now.strip_prefix(DONE) {
            return ended(name, code.trim().parse().ok());
        }
        if let Some(why) = now.strip_prefix(FAILED) {
            return Err(format!("Can't start {name}: {why}"));
        }
        if closed.is_none() && matches!(terminal.try_wait(), Ok(Some(_)) | Err(_)) {
            closed = Some(Instant::now());
        }
        if closed.is_some_and(|at| at.elapsed() > START_WITHIN) {
            return Err(format!("The terminal closed before {name} started"));
        }
    }
}

/// `tako-app --edit-in-terminal <dir>`: runs the editor here, in the terminal, and says how it
/// ended. Returns the exit code.
pub(crate) fn help(dir: &Path) -> i32 {
    match helped(dir) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("tako-app: {e}");
            1
        }
    }
}

fn helped(dir: &Path) -> std::io::Result<i32> {
    let mut ask = Vec::new();
    File::open(dir.join(ARGV))?.read_to_end(&mut ask)?;
    let argv: Vec<String> = serde_json::from_slice(&ask)?;
    let mut state = File::create(dir.join(STATE))?;
    // Where locks don't work the state alone has to do.
    let _unlocked = state.lock();
    state.write_all(STARTED.as_bytes())?;
    let Some((program, args)) = argv.split_first() else {
        return Ok(2);
    };
    let ran = Command::new(program).args(args).status();
    let (word, code) = match &ran {
        // `x`: stopped by a signal, so there is no code.
        Ok(s) => (
            format!("{DONE}{}", s.code().map_or("x".into(), |c| c.to_string())),
            s.code().unwrap_or(1),
        ),
        Err(e) => (format!("{FAILED}{e}"), 1),
    };
    // Written whole under another name, then moved, so a reader never sees half of it.
    let next = dir.join("state.next");
    fs::write(&next, word)?;
    fs::rename(&next, dir.join(STATE))?;
    Ok(code)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_command_splits_into_words_and_quotes_keep_spaces() {
        assert_eq!(words("code --wait"), ["code", "--wait"]);
        assert_eq!(
            words(r#" "/opt/My Editor/ed" -w '' "#),
            ["/opt/My Editor/ed", "-w", ""]
        );
        assert_eq!(words("  "), Vec::<String>::new());
    }

    #[test]
    fn the_text_comes_back_as_it_was_typed() {
        // Editors end the last line; a field without that line end doesn't get one.
        assert_eq!(field_text("a", "a\nb\n", true), "a\nb");
        assert_eq!(field_text("a\n", "a\nb\n", true), "a\nb\n");
        assert_eq!(field_text("a", "a\n\n", true), "a\n");
        assert_eq!(field_text("", "\u{feff}é\r\n  b\r\n", true), "é\n  b");
        assert_eq!(field_text("a", "a\tb\nc\n\n", false), "a b c");
    }

    fn program(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        });
        fs::write(&path, "").unwrap();
        path
    }

    fn env(dir: &Path, editor: Option<&str>) -> Env {
        Env {
            editors: [editor.map(str::to_owned), None, None],
            terminal: None,
            path: Some(dir.into()),
        }
    }

    #[test]
    fn a_windowed_editor_waits_and_has_no_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let code = program(dir.path(), "code").to_string_lossy().into_owned();
        let argv = |cmd| choose(&env(dir.path(), Some(cmd))).unwrap().argv;
        assert_eq!(argv("code"), [&code, "--wait"]);
        assert_eq!(argv("code -n --wait"), [&code, "-n", "--wait"]);
        assert_eq!(argv("code -w"), [&code, "-w"]);
        let found = choose(&env(dir.path(), None)).unwrap();
        assert_eq!((found.name.as_str(), found.terminal), ("code", None));
    }

    #[test]
    fn a_missing_editor_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let why = choose(&env(dir.path(), Some("nvim"))).unwrap_err();
        assert!(why.contains("Can't find nvim"), "{why}");
        let why = choose(&env(dir.path(), Some(" "))).unwrap_err();
        assert!(why.contains("$EDITOR"), "{why}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_terminal_editor_gets_the_terminal_you_use() {
        let dir = tempfile::tempdir().unwrap();
        program(dir.path(), "nvim");
        let why = choose(&env(dir.path(), Some("nvim"))).unwrap_err();
        assert!(why.contains("$TERMINAL"), "{why}");
        for name in ["alacritty", "xdg-terminal-exec", "mine"] {
            program(dir.path(), name);
        }
        let full = |n: &str| dir.path().join(n).to_string_lossy().into_owned();
        let terminal = |own: Option<&str>| {
            let mut e = env(dir.path(), Some("nvim"));
            e.terminal = own.map(str::to_owned);
            choose(&e).unwrap().terminal.unwrap()
        };
        assert_eq!(terminal(None), [full("xdg-terminal-exec")]);
        assert_eq!(
            terminal(Some("alacritty")),
            [full("alacritty"), "-e".into()]
        );
        assert_eq!(terminal(Some("mine")), [full("mine"), "-e".into()]);
        // One that isn't installed is passed over.
        assert_eq!(terminal(Some("kitty")), [full("xdg-terminal-exec")]);
    }

    /// A stand-in for an editor: `script` runs with the file as `$1`.
    #[cfg(unix)]
    fn stand_in(script: &str) -> Editor {
        Editor {
            name: "ed".into(),
            argv: ["/bin/sh", "-c", script, "ed"].map(str::to_owned).into(),
            terminal: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn edits_come_back_and_failures_keep_the_text() {
        let text = "Größe: 日本語\n\n  - \"quotes\" $HOME `x`";
        let run = |script: &str| edit(&stand_in(script), "task.md", text, true);
        assert_eq!(
            run("printf 'more\\n' >> \"$1\""),
            Outcome::Text(format!("{text}\nmore"))
        );
        assert_eq!(run("sleep 0.5"), Outcome::Same);
        assert_eq!(run(": > \"$1\""), Outcome::Text(String::new()));
        let failed = |script: &str| match run(script) {
            Outcome::Failed(why) => why,
            other => panic!("{script}: {other:?}"),
        };
        assert!(failed("exit 3").contains("error 3"));
        let kept = |why: &str| PathBuf::from(why.rsplit(" is in ").next().unwrap());
        let clear = |why: &str| fs::remove_dir_all(kept(why).parent().unwrap()).unwrap();
        let why = failed("true");
        assert!(why.contains("returned at once"));
        clear(&why);
        let why = failed("printf new > \"$1\"; exit 1");
        assert_eq!(fs::read_to_string(kept(&why)).unwrap(), "new");
        clear(&why);
        let why = failed("printf '\\377' > \"$1\"");
        assert!(why.contains("plain text"));
        clear(&why);
        assert!(failed("rm \"$1\"").contains("read the text back"));
        let mut missing = stand_in("");
        missing.argv = vec!["/nowhere/ed".into()];
        assert!(matches!(
            edit(&missing, "task.md", text, true),
            Outcome::Failed(why) if why.contains("Can't start ed")
        ));
    }

    /// The helper's side: runs `script` as the editor of `dir`.
    #[cfg(unix)]
    fn helper(dir: &Path, script: &str) -> std::thread::JoinHandle<i32> {
        let argv = ["/bin/sh", "-c", script];
        fs::write(dir.join(ARGV), serde_json::to_vec(&argv).unwrap()).unwrap();
        let dir = dir.to_owned();
        std::thread::spawn(move || help(&dir))
    }

    #[cfg(unix)]
    #[test]
    fn a_terminal_that_returns_at_once_is_still_waited_for() {
        // As terminals that hand the window to a running process do.
        let gone = || {
            Command::new("/bin/sh")
                .args(["-c", "exit 0"])
                .spawn()
                .unwrap()
        };
        let dir = tempfile::tempdir().unwrap();
        let at = Instant::now();
        let ran = helper(dir.path(), "sleep 0.5");
        assert_eq!(wait_for_helper("nvim", &mut gone(), dir.path()), Ok(()));
        assert!(at.elapsed() >= Duration::from_millis(500));
        assert_eq!(ran.join().unwrap(), 0);

        let dir = tempfile::tempdir().unwrap();
        let ran = helper(dir.path(), "exit 1");
        let why = wait_for_helper("nvim", &mut gone(), dir.path()).unwrap_err();
        assert!(why.contains("error 1"), "{why}");
        assert_eq!(ran.join().unwrap(), 1);

        // The window was closed: the state still says started, and nothing holds its lock.
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(STATE), STARTED).unwrap();
        assert_eq!(wait_for_helper("nvim", &mut gone(), dir.path()), Ok(()));
    }
}
