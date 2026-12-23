//! Running the editor for a text field: which editor, the file it edits, and reading the text
//! back.
//!
//! An editor with its own window (VS Code, Zed) is started with its wait flag and waited for on a
//! thread. A terminal editor (Neovim, Helix) runs in a terminal inside Tako
//! ([`crate::terminal::embed`]).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// An editor back sooner than this, with nothing changed, went to the background.
const AT_ONCE: Duration = Duration::from_millis(400);

/// Editors with a window of their own, and the flag that makes each wait until the file is
/// closed (none needed when empty). Any other editor runs in a terminal inside Tako.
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

/// What the choice of editor reads, so tests can set it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Env {
    /// `$EDITOR`, `$VISUAL` and `$TAKO_EDITOR`, in that order.
    pub(crate) editors: [Option<String>; 3],
    /// `$PATH`.
    pub(crate) path: Option<OsString>,
}

impl Env {
    /// This process's own.
    pub(crate) fn read() -> Self {
        let var = |name| std::env::var(name).ok();
        Self {
            editors: [var("EDITOR"), var("VISUAL"), var("TAKO_EDITOR")],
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
    /// It has a window of its own; any other runs in a terminal inside Tako.
    pub(crate) windowed: bool,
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
/// What to tell the person when there is none or it isn't installed.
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
    let known = WINDOWED.iter().find(|(n, _)| *n == name);
    if let Some((_, wait)) = known {
        let has = |flag: &str| argv.iter().any(|a| a == flag);
        // `-w` is the short form of `--wait` in every editor that has it.
        if !wait.is_empty() && !has(wait) && !(*wait == "--wait" && has("-w")) {
            argv.insert(1, (*wait).to_owned());
        }
    }
    Ok(Editor {
        name,
        argv,
        windowed: known.is_some(),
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

/// A field's text in a file of its own, while an editor has it.
#[derive(Debug)]
pub(crate) struct Draft {
    /// The editor's name.
    editor: String,
    dir: PathBuf,
    path: PathBuf,
    /// The field's text, and as written: with the line end editors want.
    text: String,
    on_disk: String,
    multiline: bool,
    started: Instant,
}

impl Draft {
    /// Writes `text` to a file called `file` that only this user can read.
    ///
    /// # Errors
    ///
    /// What to tell the person when it can't.
    pub(crate) fn new(
        editor: &Editor,
        file: &str,
        text: &str,
        multiline: bool,
    ) -> Result<Self, String> {
        let cant = |e| format!("Can't make a file for {}: {e}", editor.name);
        let dir = new_folder().map_err(cant)?;
        let mut on_disk = text.to_owned();
        if !text.is_empty() && !text.ends_with('\n') {
            on_disk.push('\n');
        }
        let path = dir.join(file);
        fs::write(&path, &on_disk).map_err(cant)?;
        Ok(Self {
            editor: editor.name.clone(),
            dir,
            path,
            text: text.to_owned(),
            on_disk,
            multiline,
            started: Instant::now(),
        })
    }

    /// The command that opens it in `editor`.
    pub(crate) fn command(&self, editor: &Editor) -> Vec<String> {
        let mut argv = editor.argv.clone();
        argv.push(self.path.to_string_lossy().into_owned());
        argv
    }

    /// The editor has closed (or why it failed): reads the text back. The file is deleted, unless
    /// it may hold text that didn't get back: then the message says where it is.
    pub(crate) fn finish(self, ran: Result<(), String>) -> Outcome {
        let Self {
            editor,
            dir,
            path,
            text,
            on_disk,
            multiline,
            started,
        } = self;
        let read = fs::read(&path);
        let changed = read.as_ref().is_ok_and(|b| b != on_disk.as_bytes());
        let kept = |why: String| format!("{why}. What you saved is in {}", path.display());
        let (outcome, keep) = match (ran, read.map(String::from_utf8)) {
            (Err(why), _) if changed => (Outcome::Failed(kept(why)), true),
            (Err(why), _) => (Outcome::Failed(why), false),
            (Ok(()), Ok(Ok(_))) if !changed && started.elapsed() < AT_ONCE => (
                Outcome::Failed(format!(
                    "{editor} returned at once. If it opens in the background, add its wait flag \
                     to $EDITOR. The text is in {}",
                    path.display()
                )),
                true,
            ),
            (Ok(()), Ok(Ok(edited))) => {
                let edited = field_text(&text, &edited, multiline);
                let outcome = if !changed || edited == text {
                    Outcome::Same
                } else {
                    Outcome::Text(edited)
                };
                (outcome, false)
            }
            (Ok(()), Ok(Err(_))) => (
                Outcome::Failed(kept(format!("{editor} didn't save plain text"))),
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
}

/// Opens `draft` in an editor with a window of its own and waits until it closes. Blocks, so it
/// runs on a thread of its own.
pub(crate) fn edit(editor: &Editor, draft: Draft) -> Outcome {
    let ran = quiet(&draft.command(editor))
        .spawn()
        .and_then(|mut c| c.wait())
        .map_err(|e| format!("Can't start {}: {e}", editor.name))
        .and_then(|status| ended(&editor.name, status.code()));
    draft.finish(ran)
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

/// How an editor that has closed ended: one that reports an error (`:cq`) leaves the field alone.
pub(crate) fn ended(name: &str, code: Option<i32>) -> Result<(), String> {
    match code {
        Some(0) => Ok(()),
        Some(code) => Err(format!(
            "{name} closed with error {code}; the text is unchanged"
        )),
        None => Err(format!("{name} was stopped; the text is unchanged")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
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
            path: Some(dir.into()),
        }
    }

    #[test]
    fn a_windowed_editor_waits() {
        let dir = tempfile::tempdir().unwrap();
        let code = program(dir.path(), "code").to_string_lossy().into_owned();
        let argv = |cmd| choose(&env(dir.path(), Some(cmd))).unwrap().argv;
        assert_eq!(argv("code"), [&code, "--wait"]);
        assert_eq!(argv("code -n --wait"), [&code, "-n", "--wait"]);
        assert_eq!(argv("code -w"), [&code, "-w"]);
        let found = choose(&env(dir.path(), None)).unwrap();
        assert_eq!((found.name.as_str(), found.windowed), ("code", true));
    }

    #[test]
    fn a_missing_editor_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let why = choose(&env(dir.path(), Some("nvim"))).unwrap_err();
        assert!(why.contains("Can't find nvim"), "{why}");
        let why = choose(&env(dir.path(), Some(" "))).unwrap_err();
        assert!(why.contains("$EDITOR"), "{why}");
    }

    #[test]
    fn a_terminal_editor_has_no_window() {
        let dir = tempfile::tempdir().unwrap();
        let nvim = program(dir.path(), "nvim").to_string_lossy().into_owned();
        let editor = choose(&env(dir.path(), Some("nvim --clean"))).unwrap();
        assert!(!editor.windowed);
        assert_eq!(editor.argv, [nvim, "--clean".into()]);
    }

    /// A stand-in for an editor: `script` runs with the file as `$1`.
    #[cfg(unix)]
    pub(crate) fn stand_in(script: &str, windowed: bool) -> Editor {
        Editor {
            name: "ed".into(),
            argv: ["/bin/sh", "-c", script, "ed"].map(str::to_owned).into(),
            windowed,
        }
    }

    #[cfg(unix)]
    #[test]
    fn edits_come_back_and_failures_keep_the_text() {
        let text = "Größe: 日本語\n\n  - \"quotes\" $HOME `x`";
        let open = |ed: &Editor| edit(ed, Draft::new(ed, "task.md", text, true).unwrap());
        let run = |script: &str| open(&stand_in(script, true));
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
        let mut missing = stand_in("", true);
        missing.argv = vec!["/nowhere/ed".into()];
        assert!(matches!(
            open(&missing),
            Outcome::Failed(why) if why.contains("Can't start ed")
        ));
    }
}
