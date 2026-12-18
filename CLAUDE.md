# Tako

Tako is a desktop app that runs a team of coding agents (Claude Code, Codex, Gemini and others) on your tasks. A Rust daemon owns every terminal session and the SQLite database; a GPUI app and the `tako` CLI talk to it over JSON-RPC on a local socket.

Stack (decided 2026-12-13): GPUI app, own Rust tokio daemon, portable-pty with alacritty_terminal, SQLite. Don't add another UI or terminal framework. See docs/adr/0002-stack.md.

## How we work

- A change is done only when `cargo xtask ci` passes.
- Git: Conventional Commits. Never push red, never force-push main.
- Security-sensitive changes (socket, auth and tokens, adapter argv, transcript parsing, worktree paths, merges) also need /security-review before commit.

## Crates

- tako-core: ids, enums, state machines, ranking (pure, no IO)
- tako-db: SQLite schema, migrations, repositories
- tako-config: settings, keybindings, themes, templates
- tako-proto: JSON-RPC types shared by daemon, CLI and app
- tako-client: async client for the socket
- tako-daemon: the `takod` binary: process, commands, outbox, event bus, reactors, sessions
- tako-pty: PTY host and terminal grid
- tako-adapters: agent CLI adapters and transcript parsers
- tako-git: branches, worktrees, merges
- tako-cli: the `tako` binary (user and agent modes)
- tako-app: the GPUI desktop app
- tako-fake-agent, tako-testkit: test helpers
- xtask: developer tasks (`cargo xtask ...`)

## Commands

- `cargo xtask ci`  full gate: fmt, clippy -D warnings, nextest, the e2e scenarios, doc tests, cargo deny
- `cargo nextest run -p <crate>`  one crate's tests
- `cargo xtask e2e <scenario>`  one end-to-end scenario
- `cargo xtask bench`  performance budgets in release (see docs/perf.md; CI runs it with `TAKO_BENCH_SLACK=3`)
- Tools the gate needs: `cargo install --locked cargo-nextest cargo-deny`
- `cargo nextest run -p <crate> <test_name_substring>`  one test
- `cargo xtask e2e --list` / `cargo xtask e2e all`  list or run every scenario (`tests/e2e/*.toml`, format in tests/e2e/README.md)
- Name a test `slow_*` or `e2e_*` to get the long timeout and the 2-thread `slow` group (.config/nextest.toml); `e2e_*` tests are excluded from the gate's main test step and run in its e2e step.
- App screenshots: run `tako-app` under Xvfb (needs mesa-vulkan-drivers); set `TAKO_HOME` to keep dev runs off your real data and OS registration.

## Architecture

- Write path in takod: an RPC request (`rpc/`) runs a command (`command.rs`, `commands/`) that validates, changes rows and appends its events to `activity_log` in one transaction (the outbox). After commit the events go on the bus (`bus.rs`, a tokio broadcast) and out to client subscriptions as JSON-RPC notifications.
- Reactors (`reactor.rs`, `orchestrator/`, `notifier.rs`, `checks.rs`) react to `activity_log` events and timers by issuing commands. Each stores its last handled seq in `event_consumer` in the same transaction as its effects, so a crash replays exactly the unhandled events.
- Sessions (`session/`): takod launches agent CLIs through tako-adapters' argv builders on a tako-pty PTY, parses their transcripts (tako-adapters `transcript/`) and recovers sessions after a restart.
- App: `connection.rs` is a background thread with its own tokio runtime that starts takod if needed, subscribes, and reconnects after a crash (not after `tako daemon stop`). It sends `Update`s to `store.rs`, a pure reducer the views read; test view rules there without a window or daemon.
- RPC method names and payload types are shared from tako-proto (`methods.rs` plus one module per area); frames are length-limited to 16 MiB (`frame.rs`).

## Rust conventions

- Edition 2024, stable toolchain pinned in rust-toolchain.toml; GPUI pinned to one version.
- Shared lints live in `[workspace.lints]`; every crate opts in with `[lints] workspace = true`.
- Dependency versions go in `[workspace.dependencies]`; crates use `dep = { workspace = true }`.
- No `unwrap` or `expect` outside tests (clippy denies them); `thiserror` in libraries, `anyhow` in binaries.
- `tracing` for logs; never log tokens, secrets or message bodies.
- All DB writes go through the daemon's single writer and the outbox.
- Spawn processes with argv, never through a shell.
- Every new state transition goes through tako-core's tables, with a test.
- A new dependency must pass `cargo deny check`; widen deny.toml only on purpose, with a comment.
