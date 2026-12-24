//! `cargo xtask dist`: this system's installers, in `target/dist`.
//!
//! - Linux: `tako-<version>-linux-<arch>.tar.gz` (with an `install.sh` for your own user) and a
//!   `.deb` for Debian and Ubuntu.
//! - macOS: `Tako-<version>.dmg` with one app for Apple silicon and Intel. It is signed ad hoc,
//!   or with `TAKO_SIGN_IDENTITY`, a "Developer ID Application" certificate in the keychain.
//! - Windows: `Tako-<version>-setup.exe` (Inno Setup, for your own user) and a `.zip`. Neither
//!   is signed.
//!
//! `takod` and `tako` always lie beside `tako-app`, which is where it looks for them. Every
//! package holds Tako's licence and those of what is built in (`THIRD-PARTY.txt`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs, io};

use serde_json::Value;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const PACKAGES: [&str; 3] = ["tako-app", "tako-daemon", "tako-cli"];
const PROGRAMS: [&str; 3] = ["tako-app", "takod", "tako"];
/// Tako's own licence.
const LICENCE: &str = "LICENSE";
const NOTICES: &str = "THIRD-PARTY.txt";

type Result<T> = std::result::Result<T, String>;

pub(crate) fn run(root: &Path, cargo: &OsStr) -> ExitCode {
    let out = root.join("target/dist");
    match make(root, cargo, &out) {
        Ok(files) => {
            for file in files {
                println!("xtask: made {}", file.display());
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("xtask: dist failed: {e}");
            ExitCode::FAILURE
        }
    }
}

fn make(root: &Path, cargo: &OsStr, out: &Path) -> Result<Vec<PathBuf>> {
    fresh(out)?;
    let work = out.join("work");
    let programs = work.join("programs");
    fs::create_dir_all(&programs).map_err(said(&programs))?;
    let targets = targets();
    build(root, cargo, targets)?;
    gather(root, targets, &programs)?;
    let notices = work.join(NOTICES);
    fs::write(&notices, third_party(root, cargo, targets)?).map_err(said(&notices))?;
    let made = match env::consts::OS {
        "macos" => dmg(root, &work, out)?,
        "windows" => windows(root, &work, out)?,
        _ => linux(root, &work, out)?,
    };
    fs::remove_dir_all(&work).map_err(said(&work))?;
    Ok(made)
}

/// The targets built: both kinds of Mac, which `lipo` joins; elsewhere this machine's own.
fn targets() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["aarch64-apple-darwin", "x86_64-apple-darwin"]
    } else {
        &[]
    }
}

fn build(root: &Path, cargo: &OsStr, targets: &[&str]) -> Result<()> {
    let mut cmd = Command::new(cargo);
    cmd.current_dir(root)
        .args(["build", "--release", "--locked"])
        .env("CARGO_PROFILE_RELEASE_STRIP", "symbols");
    for package in PACKAGES {
        cmd.args(["-p", package]);
    }
    for target in targets {
        cmd.args(["--target", target]);
    }
    call(&mut cmd)
}

/// Copies the built programs to `to`.
fn gather(root: &Path, targets: &[&str], to: &Path) -> Result<()> {
    for program in PROGRAMS {
        let file = format!("{program}{}", env::consts::EXE_SUFFIX);
        let to = to.join(&file);
        if targets.is_empty() {
            copy(&root.join("target/release").join(&file), &to)?;
        } else {
            let mut lipo = Command::new("lipo");
            lipo.arg("-create").arg("-output").arg(&to);
            for target in targets {
                lipo.arg(root.join("target").join(target).join("release").join(&file));
            }
            call(&mut lipo)?;
        }
    }
    Ok(())
}

// Linux

/// The machine's name in a Debian package.
fn deb_arch() -> &'static str {
    match env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

/// `0.1.0-rc.1` as Debian orders it: before `0.1.0`.
fn deb_version(version: &str) -> String {
    version.replacen('-', "~", 1)
}

fn linux(root: &Path, work: &Path, out: &Path) -> Result<Vec<PathBuf>> {
    let packaging = root.join("packaging");
    let name = format!("tako-{VERSION}-linux-{}", env::consts::ARCH);

    let tree = work.join(&name);
    copy_all(&work.join("programs"), &tree.join("bin"))?;
    copy(&packaging.join("icons/tako.png"), &tree.join("tako.png"))?;
    copy(
        &packaging.join("linux/tako.desktop"),
        &tree.join("tako.desktop"),
    )?;
    copy(
        &packaging.join("linux/install.sh"),
        &tree.join("install.sh"),
    )?;
    copy(&root.join(LICENCE), &tree.join(LICENCE))?;
    copy(&work.join(NOTICES), &tree.join(NOTICES))?;
    let tar = out.join(format!("{name}.tar.gz"));
    call(
        Command::new("tar")
            .args(["--owner=0", "--group=0", "-czf"])
            .arg(&tar)
            .arg("-C")
            .arg(work)
            .arg(&name),
    )?;

    let deb = work.join("deb");
    copy_all(&work.join("programs"), &deb.join("usr/lib/tako"))?;
    fs::create_dir_all(deb.join("usr/bin")).map_err(said(&deb))?;
    for program in ["tako", "tako-app"] {
        call(
            Command::new("ln")
                .arg("-s")
                .arg(format!("../lib/tako/{program}"))
                .arg(deb.join("usr/bin").join(program)),
        )?;
    }
    copy(
        &packaging.join("linux/tako.desktop"),
        &deb.join("usr/share/applications/tako.desktop"),
    )?;
    copy(
        &packaging.join("icons/tako.png"),
        &deb.join("usr/share/icons/hicolor/512x512/apps/tako.png"),
    )?;
    let doc = deb.join("usr/share/doc/tako");
    copy(&root.join(LICENCE), &doc.join("copyright"))?;
    copy(&work.join(NOTICES), &doc.join(NOTICES))?;
    let control = fs::read_to_string(packaging.join("linux/control"))
        .map_err(said(&packaging))?
        .replace("@VERSION@", &deb_version(VERSION))
        .replace("@ARCH@", deb_arch());
    let file = deb.join("DEBIAN/control");
    fs::create_dir_all(deb.join("DEBIAN")).map_err(said(&deb))?;
    fs::write(&file, control).map_err(said(&file))?;
    // GitHub allows no `~` in a file's name, so the version there is Tako's own.
    let package = out.join(format!("tako_{VERSION}_{}.deb", deb_arch()));
    call(
        Command::new("dpkg-deb")
            .args(["--root-owner-group", "--build"])
            .arg(&deb)
            .arg(&package),
    )?;
    Ok(vec![tar, package])
}

// macOS

fn dmg(root: &Path, work: &Path, out: &Path) -> Result<Vec<PathBuf>> {
    let disk = work.join("disk");
    let app = disk.join("Tako.app");
    let contents = app.join("Contents");
    copy_all(&work.join("programs"), &contents.join("MacOS"))?;
    copy(
        &root.join("packaging/icons/tako.icns"),
        &contents.join("Resources/tako.icns"),
    )?;
    let resources = contents.join("Resources");
    copy(&root.join(LICENCE), &resources.join(LICENCE))?;
    copy(&work.join(NOTICES), &resources.join(NOTICES))?;
    let plist = root.join("packaging/macos/Info.plist");
    let text = fs::read_to_string(&plist)
        .map_err(said(&plist))?
        .replace("@VERSION@", VERSION)
        // Three numbers only.
        .replace("@NUMBER@", VERSION.split('-').next().unwrap_or(VERSION));
    let plist = contents.join("Info.plist");
    fs::write(&plist, text).map_err(said(&plist))?;

    // What is inside is signed first, the bundle last. `-` signs ad hoc: Apple silicon runs
    // nothing unsigned, but people still get a warning.
    let identity = env::var("TAKO_SIGN_IDENTITY").unwrap_or_else(|_| "-".to_owned());
    for what in [
        contents.join("MacOS/takod"),
        contents.join("MacOS/tako"),
        app,
    ] {
        let mut sign = Command::new("codesign");
        sign.args(["--force", "--sign", &identity]);
        if identity != "-" {
            // Both are what notarization asks for.
            sign.args(["--options", "runtime", "--timestamp"]);
        }
        call(sign.arg(what))?;
    }
    call(
        Command::new("ln")
            .args(["-s", "/Applications"])
            .arg(disk.join("Applications")),
    )?;
    let dmg = out.join(format!("Tako-{VERSION}.dmg"));
    call(
        Command::new("hdiutil")
            .args([
                "create",
                "-volname",
                "Tako",
                "-format",
                "UDZO",
                "-srcfolder",
            ])
            .arg(&disk)
            .arg(&dmg),
    )?;
    Ok(vec![dmg])
}

// Windows

fn windows(root: &Path, work: &Path, out: &Path) -> Result<Vec<PathBuf>> {
    let name = format!("Tako-{VERSION}-windows-{}", env::consts::ARCH);
    let tree = work.join(&name);
    copy_all(&work.join("programs"), &tree)?;
    copy(&root.join(LICENCE), &tree.join("LICENSE.txt"))?;
    copy(&work.join(NOTICES), &tree.join(NOTICES))?;
    let zip = out.join(format!("{name}.zip"));
    let system = env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    call(
        // Windows' own tar, which writes zips; Git's doesn't.
        Command::new(Path::new(&system).join("System32/tar.exe"))
            .args(["-a", "-cf"])
            .arg(&zip)
            .arg("-C")
            .arg(work)
            .arg(&name),
    )?;
    let define = |name: &str, value: &OsStr| {
        let mut arg = OsString::from(format!("/D{name}="));
        arg.push(value);
        arg
    };
    call(
        Command::new(inno())
            .arg("/Qp")
            .arg(define("Version", OsStr::new(VERSION)))
            .arg(define("Tree", tree.as_os_str()))
            .arg(define("Out", out.as_os_str()))
            .arg(root.join("packaging/windows/tako.iss")),
    )?;
    Ok(vec![out.join(format!("Tako-{VERSION}-setup.exe")), zip])
}

/// Inno Setup's compiler: where it installs itself, else on the PATH.
fn inno() -> PathBuf {
    ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(env::var_os)
        .map(|dir| Path::new(&dir).join("Inno Setup 6/ISCC.exe"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| "ISCC.exe".into())
}

// The licences

/// The licence texts of every crate built into the programs, each text once with the crates it
/// is for, and of the bundled font.
fn third_party(root: &Path, cargo: &OsStr, targets: &[&str]) -> Result<String> {
    let host = host(cargo, root)?;
    let targets: Vec<&str> = if targets.is_empty() {
        vec![&host]
    } else {
        targets.to_vec()
    };
    let mut texts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut without: BTreeSet<String> = BTreeSet::new();
    for target in targets {
        let out = Command::new(cargo)
            .current_dir(root)
            .args(["metadata", "--format-version", "1", "--locked"])
            .args(["--filter-platform", target])
            .output()
            .map_err(|e| format!("cargo metadata: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        let meta: Value =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: {e}"))?;
        for krate in built_in(&meta) {
            let found = licence_files(&krate.dir);
            if found.is_empty() {
                without.insert(format!("{} ({})", krate.name, krate.licence));
            }
            for text in found {
                texts.entry(text).or_default().insert(krate.name.clone());
            }
        }
    }
    let font = root.join("crates/tako-app/assets/fonts/OFL.txt");
    let font = fs::read_to_string(&font).map_err(said(&font))?;
    let mut doc = String::from(
        "Tako is built with the open source software below. Each licence is followed by its text.\n",
    );
    if !without.is_empty() {
        let list: Vec<&str> = without.iter().map(String::as_str).collect();
        let _ = write!(
            doc,
            "\nThese name a licence but come without its text:\n{}\n",
            list.join("\n")
        );
    }
    let mut add = |title: &str, text: &str| {
        let line = "=".repeat(80);
        let _ = write!(doc, "\n{line}\n{title}\n{line}\n\n{}\n", text.trim());
    };
    add("JetBrains Mono Nerd Font", &font);
    for (text, crates) in &texts {
        let list: Vec<&str> = crates.iter().map(String::as_str).collect();
        add(&list.join(", "), text);
    }
    Ok(doc)
}

/// A crate built into the programs.
struct Crate {
    /// `serde 1.0.0`.
    name: String,
    licence: String,
    dir: PathBuf,
}

/// The crates the programs are built from: everything their packages need, dev and build
/// dependencies aside, but Tako's own.
fn built_in(meta: &Value) -> Vec<Crate> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let packages: HashMap<String, Value> = list(&meta["packages"])
        .into_iter()
        .map(|p| (text(&p["id"]), p))
        .collect();
    let nodes: HashMap<String, Value> = list(&meta["resolve"]["nodes"])
        .into_iter()
        .map(|n| (text(&n["id"]), n))
        .collect();
    let mut todo: Vec<String> = packages
        .iter()
        .filter(|(_, p)| PACKAGES.contains(&p["name"].as_str().unwrap_or_default()))
        .map(|(id, _)| id.clone())
        .collect();
    let mut seen: BTreeSet<String> = todo.iter().cloned().collect();
    while let Some(id) = todo.pop() {
        for dep in nodes.get(&id).map(|n| list(&n["deps"])).unwrap_or_default() {
            let built_in = list(&dep["dep_kinds"]).iter().any(|k| k["kind"].is_null());
            let id = text(&dep["pkg"]);
            if built_in && seen.insert(id.clone()) {
                todo.push(id);
            }
        }
    }
    seen.iter()
        .filter_map(|id| packages.get(id))
        // Tako's own crates come from no registry.
        .filter(|p| !p["source"].is_null())
        .filter_map(|p| {
            let manifest = PathBuf::from(text(&p["manifest_path"]));
            Some(Crate {
                name: format!("{} {}", text(&p["name"]), text(&p["version"])),
                licence: p["license"].as_str().unwrap_or("no licence named").to_owned(),
                dir: manifest.parent()?.to_path_buf(),
            })
        })
        .collect()
}

/// The licence and notice files at the top of a crate.
fn licence_files(dir: &Path) -> Vec<String> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.is_file())
        .filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            let name = name.to_uppercase();
            ["LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"]
                .iter()
                .any(|n| name.starts_with(n))
        })
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|p| fs::read(p).ok())
        .map(|b| {
            String::from_utf8_lossy(&b)
                .replace("\r\n", "\n")
                .trim()
                .to_owned()
        })
        .filter(|t| !t.is_empty())
        .collect()
}

/// This machine's target, as the compiler names it.
fn host(cargo: &OsStr, root: &Path) -> Result<String> {
    let out = Command::new(cargo)
        .current_dir(root)
        .arg("-vV")
        .output()
        .map_err(|e| format!("cargo -vV: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("host: ").map(str::to_owned))
        .ok_or_else(|| "cargo -vV names no host".to_owned())
}

// Files and programs

fn said(path: &Path) -> impl Fn(io::Error) -> String + use<> {
    let path = path.display().to_string();
    move |e| format!("{path}: {e}")
}

fn fresh(dir: &Path) -> Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(said(dir)(e)),
        _ => {}
    }
    fs::create_dir_all(dir).map_err(said(dir))
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).map_err(said(dir))?;
    }
    fs::copy(from, to).map(drop).map_err(said(from))
}

/// Copies the files of the folder `from` to the folder `to`.
fn copy_all(from: &Path, to: &Path) -> Result<()> {
    for entry in fs::read_dir(from).map_err(said(from))? {
        let entry = entry.map_err(said(from))?;
        copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

fn call(cmd: &mut Command) -> Result<()> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    println!("xtask: ==> {name}");
    match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("{name} failed ({s})")),
        Err(e) => Err(format!("can't start {name}: {e}")),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn a_release_candidate_sorts_before_its_release_on_debian() {
        assert_eq!(deb_version("0.1.0-rc.1"), "0.1.0~rc.1");
        assert_eq!(deb_version("0.1.0"), "0.1.0");
    }

    #[test]
    fn only_what_is_built_in_is_listed() {
        let package = |name: &str, source: Value| {
            json!({"id": name, "name": name, "version": "1.0.0", "license": "MIT",
                   "source": source, "manifest_path": format!("/r/{name}/Cargo.toml")})
        };
        let dep = |pkg: &str, kind: Value| json!({"pkg": pkg, "dep_kinds": [{"kind": kind}]});
        let meta = json!({
            "packages": [
                package("tako-cli", Value::Null), package("tako-core", Value::Null),
                package("a", json!("registry")), package("b", json!("registry")),
                package("test-only", json!("registry")), package("build-only", json!("registry")),
                package("unused", json!("registry")),
            ],
            "resolve": {"nodes": [
                {"id": "tako-cli", "deps": [dep("tako-core", Value::Null),
                    dep("test-only", json!("dev")), dep("build-only", json!("build"))]},
                {"id": "tako-core", "deps": [dep("a", Value::Null)]},
                {"id": "a", "deps": [dep("b", Value::Null)]},
            ]},
        });
        let names: Vec<String> = built_in(&meta).into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["a 1.0.0", "b 1.0.0"]);
    }

    #[test]
    fn the_packaging_files_are_there() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packaging");
        for file in [
            "icons/tako.png",
            "icons/tako.ico",
            "icons/tako.icns",
            "linux/control",
            "linux/install.sh",
            "linux/tako.desktop",
            "macos/Info.plist",
            "windows/tako.iss",
        ] {
            assert!(root.join(file).is_file(), "{file}");
        }
    }
}
