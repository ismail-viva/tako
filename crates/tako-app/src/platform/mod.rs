//! Native platform integration (step 8.1): what makes Tako behave like an app of its OS.
//!
//! GPUI 0.3 already gives system notifications, the Dock menu (the jump list on Windows),
//! `tako://` URLs on macOS, and reveal and open for paths; this module adds the rest behind one
//! small trait, [`Native`], with an implementation per OS in `macos.rs`, `windows.rs` and
//! `linux.rs`: open at login, the app icon's count badge, `tako://` registration, and the
//! system accent colour and reduced-motion setting. Beside it: deep-link parsing
//! ([`deeplink`]), a one-instance mailbox so a second launch (a link, a launcher quick action,
//! a jump list task) hands over to the running app, the Dock menu, which approvals become
//! notifications, and how a worktree opens in an editor.
//!
//! Every process this module starts is spawned with argv, never through a shell.

pub(crate) mod deeplink;
#[cfg_attr(
    not(target_os = "linux"),
    allow(dead_code, reason = "built on every OS so its tests run in CI")
)]
mod linux;
#[cfg_attr(
    not(target_os = "macos"),
    allow(dead_code, reason = "built on every OS so its tests run in CI")
)]
mod macos;
#[cfg_attr(
    not(target_os = "windows"),
    allow(dead_code, reason = "built on every OS so its tests run in CI")
)]
mod windows;

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gpui::Rgba;
use tako_proto::approval::ApprovalRow;

use self::deeplink::DeepLink;

/// What the OS says about the look: its accent colour and whether to cut motion.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Prefs {
    /// The accent the user picked in the OS, when it reports one.
    pub(crate) accent: Option<Rgba>,
    /// Reduce motion is on.
    pub(crate) reduce_motion: bool,
}

/// One OS's integration. Calls may start short helper processes, so the app makes them off
/// the main thread, except [`Native::set_badge`], which macOS needs on the main thread.
pub(crate) trait Native: Send + Sync {
    /// Registers (or removes) Tako as a login item that starts `exe`.
    ///
    /// # Errors
    ///
    /// When the login item can't be written or removed.
    fn launch_at_login(&self, on: bool, exe: &Path) -> io::Result<()>;

    /// Makes `tako://` links open `exe`, where that is done at run time.
    ///
    /// # Errors
    ///
    /// When the registration can't be written.
    fn register_links(&self, exe: &Path) -> io::Result<()>;

    /// Shows `count` on the app's icon; 0 clears it.
    fn set_badge(&self, count: u64);

    /// The OS's accent colour and reduced-motion setting.
    fn prefs(&self) -> Prefs;
}

/// This OS's [`Native`].
#[must_use]
pub(crate) fn native() -> &'static dyn Native {
    #[cfg(target_os = "macos")]
    {
        &macos::MacOs
    }
    #[cfg(target_os = "windows")]
    {
        &windows::Windows
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        &linux::Linux
    }
}

/// `program`, which on Windows opens no console window of its own.
pub(crate) fn quiet_command(program: &str) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut, reason = "only Windows changes it"))]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, CREATE_NO_WINDOW);
    }
    cmd
}

/// Runs `program` with `args` and returns its standard output when it succeeds.
pub(crate) fn run_out(program: &str, args: &[&str]) -> Option<String> {
    let out = quiet_command(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Starts `program` with `args` and reaps it on a thread; failures are only logged.
pub(crate) fn fire(program: &str, args: &[&str]) {
    let mut cmd = quiet_command(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match cmd.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => tracing::debug!(%e, program, "can't start a helper"),
    }
}

/// A `#RRGGBB` colour.
pub(crate) fn hex(code: &str) -> Option<Rgba> {
    crate::theme::parse_color(code)
}

/// Writes `text` to `path` unless it already holds it; whether it wrote.
pub(crate) fn write_if_changed(path: &Path, text: &str) -> io::Result<bool> {
    if fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, text)?;
    Ok(true)
}

/// Removes `path`; a file that isn't there is fine.
pub(crate) fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Whether Tako may touch the system (login items, link handlers): not under `TAKO_HOME`, which
/// tests and side-by-side homes use, so they never register a throwaway build.
#[must_use]
pub(crate) fn may_register() -> bool {
    std::env::var_os("TAKO_HOME").is_none_or(|h| h.is_empty())
}

/// The Dock menu (the jump list on Windows, whose tasks relaunch Tako with
/// `--dock-action N`): Needs you with its count, and New task, in this order.
pub(crate) const DOCK_LINKS: [DeepLink; 2] = [DeepLink::NeedsYou, DeepLink::NewTask];

/// The Dock menu items' titles, matching [`DOCK_LINKS`].
#[must_use]
pub(crate) fn dock_titles(needs_you: u64) -> [String; 2] {
    [
        if needs_you == 0 {
            "Needs You".to_owned()
        } else {
            format!("Needs You ({needs_you})")
        },
        "New Task…".to_owned(),
    ]
}

/// What a launch was asked to do, from its arguments: a `tako://` link or a jump list task.
#[must_use]
pub(crate) fn link_arg(arg: &str, next: Option<&str>) -> Option<DeepLink> {
    if arg == "--dock-action" {
        let n: usize = next?.parse().ok()?;
        return DOCK_LINKS.get(n).cloned();
    }
    deeplink::parse(arg)
}

/// The one running app: a lock held for the process's life, and a mailbox directory a second
/// launch drops its link into.
pub(crate) struct Instance {
    _lock: File,
    mailbox: PathBuf,
}

/// The result of [`claim`].
pub(crate) enum Claim {
    /// This is the running app.
    First(Instance),
    /// Another app holds the lock; hand the link to it.
    Second(PathBuf),
}

/// Takes the app lock in `runtime_dir`.
///
/// # Errors
///
/// When the lock file or mailbox can't be made.
pub(crate) fn claim(runtime_dir: &Path) -> io::Result<Claim> {
    let mailbox = runtime_dir.join("links");
    fs::create_dir_all(&mailbox)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(runtime_dir.join("app.lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(Claim::First(Instance {
            _lock: lock,
            mailbox,
        })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(Claim::Second(mailbox)),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

/// Drops `link` into `mailbox` for the running app (written then renamed, so it is never
/// read half-written).
///
/// # Errors
///
/// When the file can't be written.
pub(crate) fn post(mailbox: &Path, link: &DeepLink) -> io::Result<()> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let name = format!("{nanos:032}-{}", std::process::id());
    let tmp = mailbox.join(format!("{name}.tmp"));
    let mut f = File::create(&tmp)?;
    f.write_all(link.url().as_bytes())?;
    drop(f);
    fs::rename(&tmp, mailbox.join(format!("{name}.link")))
}

impl Instance {
    /// The links posted since the last call, oldest first; each is read once.
    pub(crate) fn take(&self) -> Vec<DeepLink> {
        take(&self.mailbox)
    }
}

fn take(mailbox: &Path) -> Vec<DeepLink> {
    let Ok(dir) = fs::read_dir(mailbox) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = dir
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "link"))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|p| {
            let text = fs::read_to_string(&p).ok();
            let _ = fs::remove_file(&p);
            deeplink::parse(&text?)
        })
        .collect()
}

/// The approvals in `rows` to announce: pending ones takod has marked notified (it checks the
/// project's `automation.notify_on`) and not announced before. The first call only learns what
/// is there, so opening the app doesn't replay old ones.
pub(crate) fn fresh<'a>(
    seen: &mut Option<HashSet<String>>,
    rows: &'a [ApprovalRow],
) -> Vec<&'a ApprovalRow> {
    let first = seen.is_none();
    let seen = seen.get_or_insert_with(HashSet::new);
    let new: Vec<&ApprovalRow> = rows
        .iter()
        .filter(|r| r.status == "pending" && r.notified_at.is_some())
        .filter(|r| seen.insert(r.id.clone()))
        .collect();
    if first { Vec::new() } else { new }
}

/// What a click on a notification opens; its tag says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Opens {
    /// Needs you, on the approval with this id.
    Approval(String),
    /// The task with this key.
    Task(String),
}

/// Before a task's key in a tag; an approval's id has no colon.
const TASK_TAG: &str = "task:";

impl Opens {
    /// The notification's tag.
    #[must_use]
    pub(crate) fn tag(&self) -> String {
        match self {
            Self::Approval(id) => id.clone(),
            Self::Task(key) => format!("{TASK_TAG}{key}"),
        }
    }

    /// What a tag opens.
    #[must_use]
    pub(crate) fn of(tag: &str) -> Self {
        match tag.strip_prefix(TASK_TAG) {
            Some(key) => Self::Task(key.to_owned()),
            None => Self::Approval(tag.to_owned()),
        }
    }
}

/// The notification's headline and body for `row`.
#[must_use]
pub(crate) fn notice(row: &ApprovalRow) -> (String, String) {
    let kind = crate::needs::model::label(&row.approval_type);
    let title = match &row.task {
        Some(task) => format!("{kind} · {task}"),
        None => kind.to_owned(),
    };
    let mut body = row.title.clone();
    if let Some(first) = row
        .body
        .as_deref()
        .and_then(|b| b.lines().find(|l| !l.trim().is_empty()))
    {
        body.push_str(" — ");
        body.push_str(first.trim());
    }
    const MAX: usize = 180;
    if body.chars().count() > MAX {
        body = body.chars().take(MAX - 1).collect::<String>() + "…";
    }
    (title, body)
}

/// The editors tried, in order, for Open in editor; the first on `PATH` wins.
const EDITORS: [&str; 5] = ["zed", "cursor", "code", "subl", "idea"];

/// The argv that opens `dir` in an editor: `$TAKO_EDITOR` (split on spaces) if set, else the
/// first of [`EDITORS`] found in `path_var`. `None` means fall back to the system's opener.
#[must_use]
pub(crate) fn editor_argv(
    dir: &Path,
    tako_editor: Option<&str>,
    path_var: Option<&std::ffi::OsStr>,
) -> Option<Vec<String>> {
    let dir = dir.display().to_string();
    if let Some(cmd) = tako_editor.map(str::trim).filter(|c| !c.is_empty()) {
        let mut argv: Vec<String> = cmd.split_whitespace().map(str::to_owned).collect();
        argv.push(dir);
        return Some(argv);
    }
    EDITORS.iter().find_map(|name| {
        crate::editor::run::find_program(name, path_var)
            .map(|p| vec![p.display().to_string(), dir.clone()])
    })
}

/// The theme's accent tokens rebuilt around `accent`: the wash and ring at the seeded
/// themes' strengths, and the text form lighter on dark themes, darker on light ones.
#[must_use]
pub(crate) fn accent_tokens(accent: Rgba, dark: bool) -> [Rgba; 4] {
    let with = |a: f32| Rgba { a, ..accent };
    let fg = if dark {
        crate::theme::over(
            Rgba {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
            accent,
            0.4,
        )
    } else {
        Rgba {
            r: accent.r * 0.8,
            g: accent.g * 0.8,
            b: accent.b * 0.8,
            a: 1.0,
        }
    };
    [Rgba { a: 1.0, ..accent }, with(0.17), with(0.5), fg]
}

/// The `ui.accent` names, macOS's system colours.
#[must_use]
pub(crate) fn named_accent(name: &str) -> Option<Rgba> {
    hex(match name {
        "indigo" => "#5856D6",
        "violet" => "#AF52DE",
        "blue" => "#007AFF",
        "teal" => "#30B0C7",
        "coral" => "#FF6B5E",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::Path;

    use super::deeplink::DeepLink;
    use super::{
        Claim, Opens, accent_tokens, claim, dock_titles, editor_argv, fresh, link_arg,
        named_accent, notice, post,
    };
    use crate::needs::model::tests::row;

    #[test]
    fn jump_list_tasks_and_links_are_read_from_arguments() {
        assert_eq!(
            link_arg("--dock-action", Some("0")),
            Some(DeepLink::NeedsYou)
        );
        assert_eq!(
            link_arg("--dock-action", Some("1")),
            Some(DeepLink::NewTask)
        );
        assert_eq!(link_arg("--dock-action", Some("2")), None);
        assert_eq!(link_arg("--dock-action", None), None);
        assert_eq!(
            link_arg("tako://task/SHOP-7", None),
            Some(DeepLink::Task("SHOP-7".into()))
        );
        assert_eq!(dock_titles(0)[0], "Needs You");
        assert_eq!(dock_titles(4)[0], "Needs You (4)");
    }

    #[test]
    fn a_second_launch_hands_its_link_to_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let Claim::First(first) = claim(dir.path()).unwrap() else {
            panic!("the first claim gets the lock");
        };
        let Claim::Second(mailbox) = claim(dir.path()).unwrap() else {
            panic!("the second claim finds it taken");
        };
        post(&mailbox, &DeepLink::Task("SHOP-1".into())).unwrap();
        post(&mailbox, &DeepLink::NeedsYou).unwrap();
        std::fs::write(mailbox.join("junk.link"), "http://nope").unwrap();
        let links = first.take();
        assert_eq!(links.len(), 2, "{links:?}");
        assert!(links.contains(&DeepLink::Task("SHOP-1".into())));
        assert!(first.take().is_empty(), "each link is read once");
        drop(first);
        assert!(matches!(claim(dir.path()).unwrap(), Claim::First(_)));
    }

    #[test]
    fn only_new_approvals_takod_notified_are_announced() {
        let told = |id: &str, kind: &str| {
            let mut r = row(id, kind, 1);
            r.notified_at = Some(2);
            r
        };
        let mut seen: Option<HashSet<String>> = None;
        let old = vec![told("a1", "blocker")];
        assert!(fresh(&mut seen, &old).is_empty(), "opening replays nothing");
        let mut now = old.clone();
        now.push(row("a2", "work", 2));
        now.push(told("a3", "merge"));
        let mut decided = told("a4", "blocker");
        decided.status = "approved".into();
        now.push(decided);
        let got: Vec<&str> = fresh(&mut seen, &now)
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(got, ["a3"]);
        // a2 is announced once takod marks it notified, and only once.
        now[1].notified_at = Some(3);
        let got: Vec<&str> = fresh(&mut seen, &now)
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(got, ["a2"]);
        assert!(fresh(&mut seen, &now).is_empty());
    }

    #[test]
    fn a_click_opens_what_the_notification_is_about() {
        for opens in [
            Opens::Approval("01K000000000000000000000AB".into()),
            Opens::Task("SHOP-8".into()),
        ] {
            assert_eq!(Opens::of(&opens.tag()), opens);
        }
    }

    #[test]
    fn a_notice_names_the_type_and_task() {
        let mut r = row("a1", "blocker", 1);
        r.task = Some("SHOP-42".into());
        r.title = "Tests can't reach the DB".into();
        r.body = Some("\n  Port 5432 refused\nmore".into());
        let (title, body) = notice(&r);
        assert_eq!(title, "Blocker · SHOP-42");
        assert_eq!(body, "Tests can't reach the DB — Port 5432 refused");
        r.body = Some("x".repeat(500));
        assert_eq!(notice(&r).1.chars().count(), 180);
        for (kind, head) in [
            ("problem", "Problem · SHOP-42"),
            ("plan", "Plan · SHOP-42"),
            ("task", "Task to review · SHOP-42"),
        ] {
            r.approval_type = kind.into();
            assert_eq!(notice(&r).0, head);
        }
    }

    #[test]
    fn the_editor_comes_from_tako_editor_or_path() {
        let dir = Path::new("/wt/shop-42");
        assert_eq!(
            editor_argv(dir, Some("code --new-window"), None),
            Some(vec![
                "code".into(),
                "--new-window".into(),
                "/wt/shop-42".into()
            ])
        );
        let bin = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) { "code.cmd" } else { "code" };
        std::fs::write(bin.path().join(name), "").unwrap();
        let path = std::env::join_paths([bin.path()]).unwrap();
        let argv = editor_argv(dir, None, Some(&path)).unwrap();
        assert!(argv[0].ends_with(name), "{argv:?}");
        assert_eq!(argv[1], "/wt/shop-42");
        let empty = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([empty.path()]).unwrap();
        assert_eq!(editor_argv(dir, Some("  "), Some(&path)), None);
    }

    #[test]
    fn accents_rebuild_the_tokens() {
        let indigo = named_accent("indigo").unwrap();
        let [fill, soft, ring, dark_fg] = accent_tokens(indigo, true);
        assert!(
            (fill.a - 1.0).abs() < 1e-6
                && (soft.a - 0.17).abs() < 1e-6
                && (ring.a - 0.5).abs() < 1e-6
        );
        // The seeded Tako Dark's accent text is #9C9AFF; the rule lands close to it.
        assert!(
            (dark_fg.r - 0.61).abs() < 0.02 && dark_fg.b > 0.85,
            "{dark_fg:?}"
        );
        let light_fg = accent_tokens(indigo, false)[3];
        assert!(light_fg.r < indigo.r);
        assert_eq!(named_accent("auto"), None);
    }
}
