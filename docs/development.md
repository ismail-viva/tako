# Development

Tako is a Rust workspace: a GPUI desktop app (`tako-app`), its own daemon (`takod`) that owns
every agent terminal and the SQLite database, and the `tako` CLI. [CLAUDE.md](../CLAUDE.md) has
the crate map, architecture and conventions; [ADR 0002](adr/0002-stack.md) explains the stack and
[ADR 0003](adr/0003-workflow-engine.md) the workflow engine.

## Build

You need the Rust toolchain pinned in `rust-toolchain.toml` (`rustup` picks it up). On Linux,
also `libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libfreetype-dev libfontconfig-dev`
(Debian and Ubuntu names) and a Vulkan driver.

```sh
cargo build --release
./target/release/tako-app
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
