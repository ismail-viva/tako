# Tako progress

Plan: docs/PLAN.md  |  Stack: GPUI app + own Rust daemon (see docs/adr/0002-stack.md)

Overall: 2 of 57 steps (4%) · Phase 0: Foundations

## Current

Step: 0.3 Test harness and fake agent
Status: not started
Branch: main (Ismail: push everything to main)
Resume note: -

Next action: run step 0.3 in a fresh session. Before phase 3, add the Mac measurements to docs/adr/0002-stack.md (see Open questions). Prompt:

> Tako step 0.3. Read CLAUDE.md, PROGRESS.md and step 0.3 in docs/PLAN.md (if docs/PLAN.md is not in the repo yet, read step 0.3 in the Claude Doc "Tako build plan"). Gate: 0.2 is checked and `cargo xtask ci` passes on a clean checkout (on Linux this needs libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libfreetype-dev libfontconfig-dev, see docs/adr/0002-stack.md). Build tako-fake-agent: a binary that follows a TOML script (print text, show an idle prompt, show a permission prompt and wait for an answer, wait for input, run a command, print a session id for capture, write transcript lines in claude_jsonl format, clear its conversation, crash, exit with a code). Build tako-testkit: temp dirs, temp git repos, unique socket paths, wait-for helpers with timeouts. Add the `cargo xtask e2e <scenario>` skeleton and a nextest profile for slow tests in .config/nextest.toml. Files: crates/tako-fake-agent/, crates/tako-testkit/, xtask/src/e2e.rs, .config/nextest.toml. Write tests first for the script parser and the fake agent's behaviour, spawn processes with argv (never a shell), and keep the spike under spikes/ untouched. Verify every "Done when" item, run `cargo xtask ci`, commit and push to main, confirm CI green on macOS, Linux and Windows, update PROGRESS.md and report (skip the step tag while tag pushes are refused; see Open questions).

## Checklist

### Phase 0: Foundations
- [x] 0.1 Repo, workspace and CI — 6df60cf — 2026-12-13
- [x] 0.2 Stack spike [UI][PTY] — 8ff381f — 2026-12-13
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

### 0.2 Stack spike - 2026-12-13 - commits 8ff381f, cabf73c - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (fmt, clippy -D warnings incl. the spike, nextest incl. 7 spike unit tests, doc tests, cargo deny) and in CI on macOS, Linux and Windows: https://github.com/ismail-viva/tako/actions/runs/49092502370 (cabf73c; 8ff381f in run 49091582818). Each commit also passed CI on the session branch before it went to main. The spike ran on all three CI runners: https://github.com/ismail-viva/tako/actions/runs/49091590188 and https://github.com/ismail-viva/tako/actions/runs/49092508673.
Manual checklist (Linux, Xvfb + software Vulkan, release build): window opens with sidebar, 10,000-row list (Up/Down and click select) and a live shell; typed input echoes; `ls --color /` shows colors; ctrl-alt-t switches light/dark while the terminal has focus; cold start p50 147 ms (10 runs); key to frame p50 8 to 12 ms, p95 15 to 17 ms; one pane streams at 58 to 60 fps while parsing 31 to 44 MB/s. Full numbers and method in docs/adr/0002-stack.md. On the CI runners (VMs, no real GPU): macOS cold start p50 425 to 604 ms (over budget), key to frame p95 17 to 18.5 ms on macOS and Windows, one pane streams at 57 to 62 fps everywhere. Not checked by hand on macOS or Windows (no display in the build session).
Notes: cabf73c fixed the Windows bench (cmd.exe ignores ctrl-U, so the stream never started in the first runner run). spikes/stack-spike is a workspace member (built by the gate, not tested beyond unit tests). `stack-spike --cold-start N` and `--bench` print the measurements; .github/workflows/spike.yml runs them on the three CI runners on demand. Lessons for 7.6 are in the ADR's Consequences.

### 0.1 Repo, workspace and CI - 2026-12-13 - commit 6df60cf - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (fmt, clippy -D warnings, 16 nextest tests, doc tests, cargo deny) and in CI on macOS, Linux and Windows: https://github.com/ismail-viva/tako/actions/runs/49087911737. Negative check: a bad format and an `unwrap()` in tako-core each fail the gate.
Notes: 13 empty crates plus xtask; binaries are takod (tako-daemon), tako (tako-cli), tako-app and tako-fake-agent. xtask has no dependencies and checks that cargo-nextest and cargo-deny are installed. Pushed straight to main at Ismail's request (no step branch). /code-review could not run in this session, so the diff was reviewed by hand.

## Decisions

- 2026-12-13 (before 0.1): Stack is a GPUI app over Tako's own Rust daemon, with portable-pty and alacritty_terminal. Chosen by Ismail. Step 0.2 measures it and writes the ADR.
- 2026-12-13 (0.1): Ismail: push everything to the `main` branch. This replaces the plan's step branches and fast-forward merges; tags `step-X.Y` stay. CLAUDE.md updated.
- 2026-12-13 (0.1): Toolchain pinned to Rust 1.100.1 (latest stable on this date), rust-version 1.100 in the workspace.
- 2026-12-13 (0.1): ADR process adopted (docs/adr/0001-record-architecture-decisions.md).
- 2026-12-13 (0.2): Stack accepted: GPUI pinned to `=0.3.0` (gpui and gpui_platform from crates.io), portable-pty 0.9, alacritty_terminal 0.26, Rust 1.100.1 unchanged (docs/adr/0002-stack.md).
- 2026-12-13 (0.2): deny.toml allows MPL-2.0 for exactly three GPUI dependencies by name (cbindgen, dwrote, option-ext), not globally.
- 2026-12-13 (0.2): The ubuntu CI job installs GPUI's Linux build libraries; spike measurements run only on demand (spike.yml, workflow_dispatch), never on a schedule.
- 2026-12-13 (0.1): The gate tools are cargo-nextest and cargo-deny 0.22; CI installs them with taiki-e/install-action. xtask has no dependencies.

## Open questions

<!-- Anything a later step must resolve. -->
- docs/PLAN.md is not in the repo yet. Every step prompt says to read it there. Until it lands, sessions read the plan from the Claude Doc "Tako build plan".
- docs/data-model.md (named in CLAUDE.md) is not in the repo yet; step 1.1 needs it or the "Tako data model and agent flow" doc.
- Step tags: pushing the `step-0.1` tag from the build session was refused with HTTP 403, so no step tags are on the remote yet. Ismail can push tags himself or say to drop them; until then, sessions skip tagging and note it here.
- Mac numbers for ADR 0002 (needed before phase 3): run `cargo run --release -p stack-spike -- --cold-start 10` and `-- --bench` on Ismail's Mac (window in front; built-in display and a 60 Hz display if available), plus the manual checks listed in the ADR, and add the results to docs/adr/0002-stack.md. Windows numbers come from the spike workflow only until someone runs it on a Windows laptop.
- Possible budget misses, raised before phase 3: (1) cold start p50 was 425 to 604 ms on the macOS CI runner (budget 400 ms; Linux and Windows were 74 to 147 ms); (2) key to frame p95 was 17 to 18.5 ms on the macOS and Windows runners and 15 to 17 ms on the Linux VM (budget 16 ms; draw time is about 1 ms, so it is frame pacing). Runners are VMs without a real GPU. If the Mac numbers confirm either, Ismail decides whether to change the budget or plan the work before step 3.1.
- License: crates are `publish = false` with no license field; deny.toml ignores private crates. Choose a license before 8.5.

## Follow-ups and known issues

- 9 panes streaming at 60 fps is not measured yet (the spike has one pane by scope; one pane draws in about 1 ms). Measure in 3.1 (10-session load test) and 7.6, gate in 8.3.
- Real key-to-glass latency (OS input path included) is not measured; the spike dispatches keys inside GPUI.
