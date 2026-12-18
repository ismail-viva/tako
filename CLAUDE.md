# Tako

Tako is a desktop app that runs a team of coding agents (Claude Code, Codex, Gemini and others) on your tasks. A Rust daemon owns every terminal session and the SQLite database; a GPUI app and the `tako` CLI talk to it over JSON-RPC on a local socket.

Stack (decided 2026-12-13): GPUI app, own Rust tokio daemon, portable-pty with alacritty_terminal, SQLite. Don't add another UI or terminal framework. See docs/adr/0002-stack.md.

Source of truth: docs/PLAN.md (this build plan), docs/data-model.md (data model and agent flow), and the Tako Mac app design. If code and these disagree, stop and ask.

## How we work

- Sessions (Ismail's rule, changed 2026-12-13: "Keep 500k", "Change the compact at 40% to 50%", "Change 80% to 70%, means only resume on existing session if context is less then 70%, create new session if context is 70% or more"): Reuse the session for the next step only while its context is under 70% of 500k, compacting first when it is at 50% or more; at 70% or more start a new session, with no compact.
- One step at a time. Read PROGRESS.md first, then the step in docs/PLAN.md. Do only that step, and start the next one only when Ismail says so.
- Never skip a step or combine steps.
- A step is done only when `cargo xtask ci` passes and every "Done when" item is checked.
- Context: at 50% used, write a resume note in PROGRESS.md and compact. Report the session's context % in every step report.
- Git: commit and push straight to `main` (Ismail's rule, 2026-12-13; no step branches). Conventional Commits with `[step X.Y]`, tag `step-X.Y` once CI is green on all three OSes (tag pushes are refused for now; see PROGRESS.md). Never push red, never force-push main.
- End every session with the Step completion report from docs/PLAN.md, including the next step's prompt.
- Security-sensitive steps (2.2, 3.3, 4.1, 5.5, 8.4) also need /security-review before commit.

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
- `cargo xtask e2e <scenario>`  one end-to-end scenario (from step 0.3)
- `cargo xtask bench`  performance budgets in release (see docs/perf.md; CI runs it with `TAKO_BENCH_SLACK=3`)
- Tools the gate needs: `cargo install --locked cargo-nextest cargo-deny`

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
