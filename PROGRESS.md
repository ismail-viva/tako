# Tako progress

Plan: docs/PLAN.md  |  Stack: GPUI app + own Rust daemon (see docs/adr/0002-stack.md)

Overall: 1 of 57 steps (1%) · Phase 0: Foundations

## Current

Step: 0.2 Stack spike [UI][PTY]
Status: not started
Branch: main (Ismail: push everything to main)
Resume note: -

Next action: run step 0.2 in a fresh session. Prompt:

> Tako step 0.2. Read CLAUDE.md, PROGRESS.md and step 0.2 in docs/PLAN.md (if docs/PLAN.md is not in the repo yet, read step 0.2 in the Claude Doc "Tako build plan"). Gate: 0.1 is checked and `cargo xtask ci` passes on a clean checkout. Build the stack spike as a workspace member under spikes/ (GPUI window with a sidebar and a 10,000-row list, one live terminal pane using portable-pty plus alacritty_terminal drawn in GPUI running the user's shell, light and dark switch). Pin GPUI to one exact version or git rev in [workspace.dependencies]; if it comes from git, add that repo to allow-git in deny.toml with a comment. GPUI may need a newer Rust than 1.100.1: bump rust-toolchain.toml only if it does, and record it. Add the Linux system packages GPUI needs to the ubuntu CI job so the spike builds there; the spike is built in CI, not tested. Measure cold start, frame time while the terminal streams, and key-to-frame latency on this OS against the budgets, and write docs/adr/0002-stack.md with the decision, the pinned version and the numbers; raise any budget miss before phase 3. Commit and push to main, confirm CI green on macOS, Linux and Windows, update PROGRESS.md and report (skip the step tag while tag pushes are refused; see Open questions).

## Checklist

### Phase 0: Foundations
- [x] 0.1 Repo, workspace and CI — 6df60cf — 2026-12-13
- [ ] 0.2 Stack spike [UI][PTY]
- [ ] 0.3 Test harness and fake agent

### Phase 1: Core model
- [ ] 1.1 Core types
- [ ] 1.2 State machines
- [ ] 1.3 DB foundation and config tables
- [ ] 1.4 Work tables
- [ ] 1.5 Session, messaging and log tables
- [ ] 1.6 Seeds and built-ins
- [ ] 1.7 Settings and template schema

### Phase 2: Daemon
- [ ] 2.1 Daemon process and lifecycle
- [ ] 2.2 Local JSON-RPC transport (security)
- [ ] 2.3 Commands, outbox and event bus
- [ ] 2.4 Reactors and timers
- [ ] 2.5 Setup commands
- [ ] 2.6 User CLI foundation

### Phase 3: Sessions and terminals
- [ ] 3.1 PTY host and terminal grid [PTY]
- [ ] 3.2 Session actors and lifecycle [PTY]
- [ ] 3.3 CLI adapters (security)
- [ ] 3.4 Transcript ingestion
- [ ] 3.5 Resume and recovery [PTY]
- [ ] 3.6 Git branches and worktrees

### Phase 4: Agent CLI and messaging
- [ ] 4.1 Agent identity and permissions (security)
- [ ] 4.2 Messaging and delivery
- [ ] 4.3 Planning and work commands
- [ ] 4.4 File claims and change notes
- [ ] 4.5 Checks, approvals and notifier

### Phase 5: Orchestrator
- [ ] 5.1 Intake reactor
- [ ] 5.2 Queue and assignment reactor
- [ ] 5.3 Execution health reactor
- [ ] 5.4 QA reactor
- [ ] 5.5 Delivery reactor (security)
- [ ] 5.6 Headless end to end: CSV export

### Phase 6: App foundation [UI]
- [ ] 6.1 App skeleton and daemon connection
- [ ] 6.2 Theme and component kit
- [ ] 6.3 Navigation shell
- [ ] 6.4 Keyboard system, palette and leader

### Phase 7: Screens [UI]
- [ ] 7.1 Dashboard
- [ ] 7.2 New task overlay
- [ ] 7.3 Tasks board and list
- [ ] 7.4 Task detail
- [ ] 7.5 Needs you
- [ ] 7.6 Terminal pane [PTY]
- [ ] 7.7 Sessions
- [ ] 7.8 Watch mode
- [ ] 7.9 Activity
- [ ] 7.10 Projects and workspaces
- [ ] 7.11 Agents
- [ ] 7.12 Settings I
- [ ] 7.13 Settings II
- [ ] 7.14 Usage

### Phase 8: Hardening and release
- [ ] 8.1 Native platform integration [UI]
- [ ] 8.2 Accessibility and usability pass [UI]
- [ ] 8.3 Performance pass
- [ ] 8.4 Security pass (security)
- [ ] 8.5 Packaging and release [UI]
- [ ] 8.6 Release candidate verification

## Log

<!-- One entry per finished step, newest first:
### X.Y Title - YYYY-MM-DD - commit abc1234 - tag step-X.Y
Verified: cargo xtask ci green; <other checks>
Notes: <decisions, follow-ups, known issues>
-->

### 0.1 Repo, workspace and CI - 2026-12-13 - commit 6df60cf - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (fmt, clippy -D warnings, 16 nextest tests, doc tests, cargo deny) and in CI on macOS, Linux and Windows: https://github.com/ismail-viva/tako/actions/runs/49087911737. Negative check: a bad format and an `unwrap()` in tako-core each fail the gate.
Notes: 13 empty crates plus xtask; binaries are takod (tako-daemon), tako (tako-cli), tako-app and tako-fake-agent. xtask has no dependencies and checks that cargo-nextest and cargo-deny are installed. Pushed straight to main at Ismail's request (no step branch). /code-review could not run in this session, so the diff was reviewed by hand.

## Decisions

- 2026-12-13 (before 0.1): Stack is a GPUI app over Tako's own Rust daemon, with portable-pty and alacritty_terminal. Chosen by Ismail. Step 0.2 measures it and writes the ADR.
- 2026-12-13 (0.1): Ismail: push everything to the `main` branch. This replaces the plan's step branches and fast-forward merges; tags `step-X.Y` stay. CLAUDE.md updated.
- 2026-12-13 (0.1): Toolchain pinned to Rust 1.100.1 (latest stable on this date), rust-version 1.100 in the workspace.
- 2026-12-13 (0.1): ADR process adopted (docs/adr/0001-record-architecture-decisions.md).
- 2026-12-13 (0.1): The gate tools are cargo-nextest and cargo-deny 0.22; CI installs them with taiki-e/install-action. xtask has no dependencies.

## Open questions

<!-- Anything a later step must resolve. -->
- docs/PLAN.md is not in the repo yet. Every step prompt says to read it there. Until it lands, sessions read the plan from the Claude Doc "Tako build plan".
- docs/data-model.md (named in CLAUDE.md) is not in the repo yet; step 1.1 needs it or the "Tako data model and agent flow" doc.
- Step tags: pushing the `step-0.1` tag from the build session was refused with HTTP 403, so no step tags are on the remote yet. Ismail can push tags himself or say to drop them; until then, sessions skip tagging and note it here.
- License: crates are `publish = false` with no license field; deny.toml ignores private crates. Choose a license before 8.5.
