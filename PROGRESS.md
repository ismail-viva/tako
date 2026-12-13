# Tako progress

Plan: docs/PLAN.md  |  Stack: GPUI app + own Rust daemon (see docs/adr/0002-stack.md)

Overall: 6 of 57 steps (11%) · Phase 1: Core model, 3 of 7 done

## Current

Step: 1.4 Work tables
Status: not started
Branch: main (Ismail: push everything to main)
Resume note: -

Next action: run step 1.4 when Ismail says so. Sessions follow Ismail's rule (CLAUDE.md): a new session only when the last one is above 50% context; under 50% the same session takes the step; compact at 40%. Before phase 3, add the Mac measurements to docs/adr/0002-stack.md (see Open questions). Prompt:

> Tako step 1.4. Read CLAUDE.md, PROGRESS.md and step 1.4 in docs/PLAN.md (if docs/PLAN.md is not in the repo yet, read step 1.4 in the Claude Doc "Tako build plan"), plus the Tables section of the Claude Doc "Tako data model and agent flow" for task, task_dependency, task_note, task_workspace, task_workspace_agent, work_item, work_item_dependency, check_run and approval (docs/data-model.md is not in the repo; the repo is public). Gate: 1.3 is checked and `cargo xtask ci` passes on a clean checkout. Build on tako-db from 1.3: add migrations/0002_work.sql to `migrate::MIGRATIONS` with the same conventions (STRICT tables, ULID text ids, created_at and updated_at from the `{{now}}` default, `{{enum table.column}}` CHECKs from tako-core's `status::ENUMS`, `{{updated_at_triggers}}` at the end, `ifnull(col, '')` unique indexes where a nullable column is part of a unique key), and every unique key, index (work_item's and check_run's) and FK rule (restrict, cascade, set null) in the doc. Repos in crates/tako-db/src/repo/{task,work_item,check_run,approval}.rs using the `table_row!` macro and the generic insert/get/list/list_by/update; add the new id, enum and handle types to `text_columns!` in repo/mod.rs. Task insert takes project.next_task_no and raises it in the same transaction, so task keys (KEY-n, tako_core::TaskKey) are unique and gap-free per project. Add cycle check helpers for task and work item dependencies (refuse self-edges, duplicates and any edge that closes a cycle). Write tests first: FK behaviours; key numbering under concurrent inserts (several connections to one temp file, busy timeout, all numbers 1..n with no gaps or repeats); duplicate dependency rejected; cycles rejected. Any new dependency must pass `cargo deny check`. Done when these 9 tables exist with every constraint from the doc and task keys are unique and gap-free per project. Run `cargo xtask ci`, commit and push to main, confirm CI green on macOS, Linux and Windows, update PROGRESS.md and report with the session's context %.

## Checklist

### Phase 0: Foundations
- [x] 0.1 Repo, workspace and CI — 6df60cf — 2026-12-13
- [x] 0.2 Stack spike [UI][PTY] — 8ff381f — 2026-12-13
- [x] 0.3 Test harness and fake agent — ef00a4d — 2026-12-13

### Phase 1: Core model
- [x] 1.1 Core types — e22baa8 — 2026-12-13
- [x] 1.2 State machines — 4cfd86c — 2026-12-13
- [x] 1.3 DB foundation and config tables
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

### 1.3 DB foundation and config tables - 2026-12-13 - see the step report for the commit - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (149 tests); CI run in the step report. Tests (crates/tako-db/tests/config.rs, 18): migrate from zero on a temp file (user_version 1, WAL, foreign keys, 5 s busy timeout, every table STRICT with its trigger, FTS5 compiled in); reopening keeps data; a newer schema is refused; placeholders all expand, unclosed or unknown ones are errors, triggers follow every CREATE TABLE form; every enum CHECK in the schema is the one tako-core generates; insert/get/list/update round trips on all 10 tables; defaults; every unique key (including the null-workspace and global rows); bad enum values and every other CHECK; STRICT type errors; NOT NULL; FK restrict (adapter in use, agent that is a role default, dangling reference), cascade (workspace and project) and set null (reports_to, lead agent); updated_at moves on every update and keeps an explicit value.
Notes: `tako_db::open(path)` configures (busy timeout, WAL checked, synchronous normal, foreign keys) then migrates. `migrate`: forward-only, numbered, one transaction each, version in `PRAGMA user_version`; SQL files use placeholders `{{enum t.c}}`, `{{now}}` and `{{updated_at_triggers}}`. `repo`: `table_row!` declares each table's data struct and its `Row` impl; generic `insert`, `get`, `list`, `list_by` (column checked against the table's columns, value bound with its column type) and `update`, all returning `Record<T>` with id and timestamps. `DbError::constraint()` says which constraint a write broke (unique, check, foreign key, not null, primary key, datatype). New dependency rusqlite 0.44 with bundled SQLite (FTS5 and JSON included); cargo deny passes.

### 1.2 State machines - 2026-12-13 - commits 4cfd86c and f66a825 - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally; CI run in the step report. Tests (crates/tako-core/tests/machines.rs, 15): an expected edge list per machine written by hand from the data model; one assertion per allowed edge with its guard met, and a refusal with the guard unmet; an exhaustive check of every (status, event, guard facts) triple against the list, both ways, so a table can't miss an edge or hold an extra one; every status reachable and only terminal statuses without a way out; proptest random event sequences (256 cases x up to 200 events per machine) only ever land on a table edge, errors leave the state as it was, terminal statuses are never left, and `closed` refuses every event; the generated session Mermaid equals the data model's diagram character for character; docs/state-machines.md equals the generated docs. Negative check: adding one extra session edge failed three tests.
Notes: `tako_core::machine` has a generic `Table` (from, event, guard, to, words, basis) with `transition`, `is_terminal` and `mermaid`; `task`, `work_item` and `session` each define an event enum, a `TABLE` and `transition(from, event, &Guards)`. `TransitionError` is `NoEdge` or `GuardFailed` (with the guard). Guards are facts the caller looks up: dependencies_done, required_checks_passed, iteration_at_limit, retries_at_limit (all false by default, the cautious reading). Closed after Ismail said "Keep my picks" (2026-12-13): the edges the data model leaves out are `Basis::Decided` and marked "(added)" in docs/state-machines.md. Session: the diagram's 22 edges plus 9 decided (31); the doc's diagram is checked against the doc edges. Task: 31 edges, 15 decided (new events merge_failed and cancel). Work item: 11 edges, 6 decided. No new dependencies.

### 1.1 Core types - 2026-12-13 - commit e22baa8 - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (first full local run: cargo-nextest, cargo-deny and GPUI's Linux libraries now installed on the build machine) and in CI on macOS, Linux and Windows: https://github.com/ismail-viva/tako/actions/runs/49097285072 (e22baa8 on the session branch, then pushed to main). "Done when": a test holds every status and kind column copied from the data model doc (38 columns) and checks each maps to exactly one enum with exactly the doc's values in order; every enum round-trips through as_str, Display and FromStr; proptests round-trip workspace and project-level handles, any parsed handle prints back unchanged, and ids round-trip.
Notes: tako-core: `ids` (29 ULID newtypes, one per table, `TABLES`; strict upper-case parsing so text round-trips; `from_parts(time, random)` because tako-core never reads the clock or makes randomness), `time` (`UnixMs`), `status` (33 enums via `string_enums!`, `StringEnum` trait with KIND, COLUMNS, ALL, VALUES; `ENUMS` with `EnumInfo::sql_check` for tako-db), `handle` (`CodeName`, `ShortCode`, `KeyPrefix`, `TaskKey`, `Handle`). New deps: ulid 3 (no default features) and proptest 1 (dev, std only).

### 0.3 Test harness and fake agent - 2026-12-13 - commit ef00a4d - tag not pushed (see Open questions)
Verified: local fmt, clippy -D warnings, tests and doc tests green (stack-spike left out locally: it needs GPUI's Linux libraries and is unchanged); `cargo xtask ci` green in CI on macOS, Linux and Windows: https://github.com/ismail-viva/tako/actions/runs/49095049980 (ef00a4d on the session branch, 91 tests on each OS); main run noted in the step report. Tests: 35 fake agent unit tests (script parser, runner, claude_jsonl writer, args), 14 integration tests that spawn the fake agent as a child process and check every action, its output and exit code, 17 testkit unit tests plus 2 doc tests, 3 xtask e2e tests, and the `fake-agent-smoke` scenario. Negative checks: a scenario with a missing output line fails with "stdout lacks ..."; `cargo xtask e2e nope` lists the known scenarios.
Notes: Fake agent: `tako-fake-agent --script s.toml [--session-id|--resume ID] [--transcript PATH]`; actions print, idle, permission, wait_input, run (argv, never a shell), session_id, transcript (claude_jsonl: user, assistant, tool_use, tool_result), clear (new session id and transcript file), sleep, crash (abort), exit. Exit codes 1 denied, 2 usage, 3 step failed, 4 stdin closed, 5 timeout. Default prompts are first guesses; step 3.3 sets them per adapter from real CLI output. Testkit: temp_dir, TempRepo (git with global and system config ignored), SocketPath, wait_for/wait_for_some/wait_for_file with `TAKO_TEST_TIMEOUT_SCALE`, TestProcess. `cargo xtask e2e <scenario>|all|--list` runs the nextest `e2e` profile; the scenario executor is crates/tako-fake-agent/tests/e2e_scenarios.rs for now and also runs in the normal suite. Slow tests are named `slow_*` or `e2e_*` (.config/nextest.toml). cargo-nextest and cargo-deny were not installed in this session, so nextest, the nextest config and cargo deny were checked only in CI.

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
- 2026-12-13 (0.3): New workspace dependencies serde, serde_json, toml 0.9 (fake agent scripts and transcripts), tempfile and thiserror 2 (testkit).
- 2026-12-13 (0.3): Ismail changed the session rule: "Create new session if the context window is more then 50%. Use the same session if that session context window is below 50%. Compact on 40%." CLAUDE.md and the plan Doc were updated to match in 1.1 (the 60% cap is gone).
- 2026-12-13 (1.2): Session table is exactly the data model's diagram, even where the lifecycle text implies more (see Open questions). Guards are passed in as facts (`Guards`), never looked up by tako-core; limits are stored as "at limit" so the default is cautious. When two edges share a status and event, the first whose guard holds is taken (QA failure: back to in_progress under the iteration limit, blocked at it). Retry needs retries under the limit; reassign needs retries at the limit. auto_merge goes in_review -> merging, skipping awaiting_approval.
- 2026-12-13 (1.2): docs/state-machines.md is generated by a test (`TAKO_BLESS=1 cargo nextest run -p tako-core` rewrites it) instead of adding insta; insta can come in with the parser steps.
- 2026-12-13 (1.2): Ismail: "Keep my picks" for the edges the data model leaves out. Task: clarifying -> backlog when the clarification is answered; blocked -> in_progress when the blocker is answered; done and cancelled -> archived; cancel from every status but done, cancelled and archived; merging -> blocked when a merge or final verification fails; an agent's blocker does not move the task (no in_progress -> blocked). Work item: blocked means the agent raised a blocker (in_progress <-> blocked), dependencies keep an item in todo; cancel from todo, in_progress, blocked and failed. Session: starting -> failed (launch error) and -> interrupted (shutdown); idle and waiting_approval -> failed (lost heartbeat); waiting_approval -> stopped; failed and interrupted -> closed on unassign or archive. These are not in the data model Doc yet.
- 2026-12-13 (1.1): Character rules the data model doesn't spell out, chosen so handles split unambiguously: code names and workspace short codes are a lower-case letter then lower-case letters, digits, '-' or '_' (at most 32 and 16); key prefixes are an upper-case letter then upper-case letters or digits (at most 10); task numbers are 1 or more with no leading zeros. Parsing is exact (no case folding).
- 2026-12-13 (1.1): agent.role is an enum (developer, tester, reviewer, planner, designer, custom), separate from project_role_default.role (planner, lead, developer, tester, reviewer) and task_workspace_agent.role (developer, tester, reviewer, lead), because the doc lists a different set for each column.
- 2026-12-13 (1.1): A handle always has a task key. A planner session with no task has no handle form in the data model yet; raise it if 5.1 needs one.
- 2026-12-13 (1.1): New workspace dependencies ulid 3 (default features off: no rand, no clock) and proptest 1 (dev only; default features off, std on: no fork or timeout).
- 2026-12-13 (1.3): Schema choices the data model leaves open: STRICT tables; created_at and updated_at default to the database clock in unix ms; the updated_at trigger sets now, never earlier than old + 1 ms, and only when an update leaves updated_at unchanged; a nullable column in a unique key is indexed as `ifnull(col, '')` so global rows (no project, no workspace) still clash; setting.scope_id is '' for global and must be set otherwise; workspace.color must be `#RRGGBB`; cli_adapter.resume_pattern is required when resume_strategy is capture; JSON columns must be valid JSON, and arrays or objects where the doc says so. Lists come back in insert order (rowid), since ids made in the same millisecond sort by their random part.
- 2026-12-13 (0.1): The gate tools are cargo-nextest and cargo-deny 0.22; CI installs them with taiki-e/install-action. xtask has no dependencies.

## Open questions

<!-- Anything a later step must resolve. -->
- docs/PLAN.md is not in the repo yet. Every step prompt says to read it there. Until it lands, sessions read the plan from the Claude Doc "Tako build plan".
- docs/data-model.md (named in CLAUDE.md) is not in the repo, and the repo is public. Ismail agreed steps read the Claude Doc "Tako data model and agent flow" instead (1.1 did).
- Step tags: pushing the `step-0.1` tag from the build session was refused with HTTP 403, so no step tags are on the remote yet. Ismail can push tags himself or say to drop them; until then, sessions skip tagging and note it here.
- Mac numbers for ADR 0002 (needed before phase 3): run `cargo run --release -p stack-spike -- --cold-start 10` and `-- --bench` on Ismail's Mac (window in front; built-in display and a 60 Hz display if available), plus the manual checks listed in the ADR, and add the results to docs/adr/0002-stack.md. Windows numbers come from the spike workflow only until someone runs it on a Windows laptop.
- Possible budget misses, raised before phase 3: (1) cold start p50 was 425 to 604 ms on the macOS CI runner (budget 400 ms; Linux and Windows were 74 to 147 ms); (2) key to frame p95 was 17 to 18.5 ms on the macOS and Windows runners and 15 to 17 ms on the Linux VM (budget 16 ms; draw time is about 1 ms, so it is frame pacing). Runners are VMs without a real GPU. If the Mac numbers confirm either, Ismail decides whether to change the budget or plan the work before step 3.1.
- License: crates are `publish = false` with no license field; deny.toml ignores private crates. Choose a license before 8.5.

## Follow-ups and known issues

- 9 panes streaming at 60 fps is not measured yet (the spike has one pane by scope; one pane draws in about 1 ms). Measure in 3.1 (10-session load test) and 7.6, gate in 8.3.
- Real key-to-glass latency (OS input path included) is not measured; the spike dispatches keys inside GPUI.
