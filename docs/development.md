# Development

Tako is a Rust workspace: a GPUI desktop app (`tako-app`), its own daemon (`takod`) that owns
every agent terminal and the SQLite database, and the `tako` CLI. [CLAUDE.md](../CLAUDE.md) has
the crate map, architecture and conventions; [ADR 0002](adr/0002-stack.md) explains the stack and
[ADR 0003](adr/0003-workflow-engine.md) the workflow engine and
[ADR 0004](adr/0004-workflow-graphs-per-profile.md) its graphs per profile.

## Build

You need the Rust toolchain pinned in `rust-toolchain.toml` (`rustup` picks it up). On Linux,
also `libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libfreetype-dev libfontconfig-dev`
(Debian and Ubuntu names) and a Vulkan driver.

```sh
cargo build --release
./target/release/tako      # opens the app; tako-app does too, and stays in the terminal
```

## Test

```sh
cargo install --locked cargo-nextest cargo-deny   # once
cargo xtask ci                                    # the full gate: fmt, clippy, tests, e2e, doc tests, deny
cargo nextest run -p tako-core                    # one crate's tests
cargo xtask e2e --list                            # end-to-end scenarios (tests/e2e/)
cargo xtask bench                                 # performance budgets (see perf.md)
```

Set `TAKO_HOME` to keep development runs away from your real data. Commits follow Conventional
Commits, and a change is done only when `cargo xtask ci` passes on Linux, Windows and macOS.

## Installers

`cargo xtask dist` builds this system's installers into `target/dist`:

| System | Files | Needs |
| --- | --- | --- |
| Linux | `tako-<version>-linux-x86_64.tar.gz` with an `install.sh` for your own user, and a `.deb` | `dpkg-deb`. Build on an old system: the programs need its glibc or a newer one |
| macOS | `Tako-<version>.dmg`, one app for Apple silicon and Intel | Xcode's tools and both Rust targets (`rustup target add x86_64-apple-darwin aarch64-apple-darwin`) |
| Windows | `Tako-<version>-setup.exe`, for your own user, and a `.zip` | [Inno Setup 6](https://jrsoftware.org/isinfo.php) |

`tako-app`, `takod` and `tako` always lie in one folder: `tako` opens the `tako-app` beside it. The packages hold Tako's
[license](../LICENSE) and those of everything built in (`THIRD-PARTY.txt`).

On GitHub, run the **CI** workflow by hand with **installers** on. It builds all three, installs
them, starts takod from there, updates over a running one and removes them. It publishes nothing;
**keep** saves the files with the run for five days.

**Signing.** Without certificates, macOS and Windows warn people before the first start. On a Mac,
set `TAKO_SIGN_IDENTITY` to a "Developer ID Application" certificate in the keychain; the disk
image must then still be notarized (`xcrun notarytool submit`, `xcrun stapler staple`). The Windows
files aren't signed yet.

**Updating.** takod keeps running when the window is closed, so a new version takes over only once
the old takod has stopped. The Windows installer and `install.sh` stop it. After a new `.deb` or
`.dmg`, run `tako daemon restart`. The database moves forward only: an older Tako can't open it.

## Starting with a new database

Tako makes its database at the first start, with the built-in agents, workflows and settings. A
database from 0.1.0-rc.1 or any build before the single schema can't be opened; Tako says so, names
the file and leaves it alone. To start again with an empty one (Linux, default folders):

```sh
tako daemon stop
ls ~/.tako/wt                                  # agents' worktrees: is there work you want?
mv ~/.local/share/tako ~/tako-old              # the database and its backups; delete it once sure
rm -rf ~/.tako/wt                              # their folders; task numbers start again at 1
```

Then, in each repo you had in Tako, drop what git remembers of those worktrees and the branches you
don't need, because a new task with an old task's name would take up its branch:

```sh
git worktree prune
git branch --list 'tako/*'                     # then: git branch -D <branch>
```

Start Tako and add your project and its repos again. Quit the app before the first step, or it
starts takod again. On a Mac the folder is `~/Library/Application Support/Tako`, on Windows
`%LOCALAPPDATA%\Tako`; with `TAKO_HOME` set, everything is in that folder.

**Releasing.** Set the version in `Cargo.toml` (`[workspace.package]`), write its entry in
[CHANGELOG.md](../CHANGELOG.md), run the CI workflow with **installers** and **keep** on, and
attach those files to the GitHub release.

The app icon is made by `packaging/icons/make.py`.
