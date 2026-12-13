# Tako progress

Plan: docs/PLAN.md  |  Stack: GPUI app + own Rust daemon (see docs/adr/0002-stack.md)

Overall: 13 of 57 steps (23%) · Phase 2: Daemon, 3 of 6 done

## Current

Step: 2.4 Reactors and timers
Status: not started
Branch: main (Ismail: push everything to main)
Resume note: -

Next action: run step 2.4 when Ismail says so. Sessions follow Ismail's rule (CLAUDE.md): Reuse the session for the next step only while its context is under 70% of 500k, compacting first when it is at 50% or more; at 70% or more start a new session, with no compact. Before phase 3, add the Mac measurements to docs/adr/0002-stack.md (see Open questions). Prompt:

> Tako step 2.4. Read CLAUDE.md, PROGRESS.md and step 2.4 in PLAN.md, plus only the event_consumer and Architecture (reactors, timers) parts of the data model doc. Gate: 2.3 is checked and `cargo xtask ci` passes. Build crates/tako-daemon/src/{reactor,timer}.rs: a Reactor trait (name, events it handles, handler that issues commands through `command::run`); event_consumer bookkeeping with replay from last seq at start (read with `bus::since`/`activity::after`, then follow the bus); idempotency helpers; a timer scheduler rebuilt from database state at start, no polling loops; a notifier reactor stub; an RPC reporting each reader's lag. Tests first, with a fake clock: a crash mid-handling replays each event once with no double effects; timers fire at the right time. Run `cargo xtask ci` once, commit and push to main once (`git push origin HEAD:main`), check the main CI run once, update PROGRESS.md, report in about 10 lines with the session's context %. Work quickly at medium effort; read only what the step needs.

### Phase 0: Foundations
- [x] 0.1 Repo, workspace and CI — 6df60cf — 2026-12-13
- [x] 0.2 Stack spike [UI][PTY] — 8ff381f — 2026-12-13
- [x] 0.3 Test harness and fake agent — ef00a4d — 2026-12-13

### Phase 1: Core model
- [x] 1.1 Core types — e22baa8 — 2026-12-13
- [x] 1.2 State machines — 4cfd86c — 2026-12-13
- [x] 1.3 DB foundation and config tables
- [x] 1.4 Work tables — 2026-12-13
- [x] 1.5 Session, messaging and log tables — 2026-12-13
- [x] 1.6 Seeds and built-ins — 2026-12-13
- [x] 1.7 Settings and template schema — 2026-12-13

### Phase 2: Daemon
- [x] 2.1 Daemon process and lifecycle — 2026-12-13
- [x] 2.2 Local JSON-RPC transport (security) — 2026-12-13
- [x] 2.3 Commands, outbox and event bus — 2026-12-13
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

### 2.3 Commands, outbox and event bus - 2026-12-13 - see the step report for the commit - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (229 tests), then a socket test added (crates/tako-daemon/tests/rpc.rs: `activity.since` on a fresh daemon is empty with until 0, a bad entity_type filter is InvalidParams, a valid filter subscribes); review agent found no blocking issues. Tests (crates/tako-daemon/src/command.rs): a transition commits its row and one `task.status_changed` event (seq 1); a refused transition and a command that fails after writing leave the task unchanged, no activity row and nothing on the bus; 4 threads x 25 commands reach a subscriber as seq 1..100 in order; a subscriber 16 behind on a 4-slot bus gets `{"lagged": n}`, pages `activity.since` and ends with exactly 1..20; filters pick by project and entity.
Notes: `command::run(db, bus, actor, f)` runs `f` in BEGIN IMMEDIATE on the single writer (`rpc::Shared.db`), appends its `Change`s to activity_log, commits, then publishes under the same lock (so bus order is seq order). `command::transition_task` goes through `tako_core::machine::task`. bus.rs: `Event::{Heartbeat, Activity}` replaces `rpc::Event`; `bus::forward` feeds one subscription. tako-proto: topic `activity`, `SubscribeParams.filter` (`ActivityFilter`: project_id, entity_type, entity_id), `ActivityEntry`, `activity.since` (after, limit up to 1000, filter; returns entries and `until`, the last seq scanned). No command is wired to RPC yet (`mod command` carries `expect(dead_code)` until 2.4/2.5). Follow-ups: at 4.1 force agent callers' `activity.since`/subscribe filter to their own project; when real commands land, move DB work off the async runtime (`spawn_blocking`) so a long transaction can't stall heartbeats and connections.

### 2.2 Local JSON-RPC transport - 2026-12-13 - see the step report for the commit - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (224 tests); /security-review found nothing high-confidence. Integration tests (crates/tako-daemon/tests/rpc.rs, real takod on every OS): a user client says hello, pings, subscribes to daemon.heartbeat, gets an event and unsubscribes; an agent with the right token for an open session is `Caller::Agent`, while a wrong token, a closed session, an unknown or garbled session id are refused with exit code 4; a wrong protocol version is refused (exit 4); an oversize length, a zero length and invalid JSON get a ParseError (exit 4) and the connection closes; a request before hello is refused and closed; the daemon keeps serving after all of these; the Unix socket is 0600 and removed on stop. Proptests on the frame decoder, plus a cargo-fuzz target (fuzz/, its own workspace) run for 30 s in a new CI job on nightly.
Notes: tako-proto has frame (4-byte big-endian length, 1 MiB limit checked at the header), rpc (JSON-RPC 2.0 types, error codes mapped to the doc's exit codes 2/3/4/5), token (hex of 32 random bytes, sha-256, constant-time compare) and methods (hello, ping, subscribe, unsubscribe, the `event` notification). tako-client has an async `Client::connect(address, hello)` and `call::<M>()`. The server is crates/tako-daemon/src/rpc/; takod listens before printing ready, and the ready line now ends with `socket=<address>` (to end of line). On Windows the pipe is `\\.\pipe\tako-<user>`, with a hash of the home added under TAKO_HOME so parallel daemons don't meet; its ACL allows only the owner and SYSTEM and denies network logons.

### 2.1 Daemon process and lifecycle - 2026-12-13 - see the step report for the commit - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (212 tests). Integration tests (crates/tako-daemon/tests/lifecycle.rs, run the real takod with its own TAKO_HOME on every OS): closing stdin stops it with clean_shutdown and stopped_at set, the next start reports previous=clean, and a log file exists; SIGTERM and SIGINT stop it cleanly (Unix); a killed daemon is reported as previous=crash on the next start and its row keeps clean_shutdown false; a second instance exits with code 3 and "takod is already running (pid N)" while the first keeps running. Unit tests: start, heartbeat, stop and crash classification on the database; the lock is exclusive and freed on drop; TAKO_HOME paths; the runtime dir is 0700.
Notes: crates/tako-daemon/src/{main,lifecycle,paths}.rs. takod opens and migrates the database, runs `seed_builtins` at every start, heartbeats every `session.heartbeat_seconds` (default 5), prints `ready pid=<pid> instance=<id> previous=<none|clean:<id>|crash:<id>>` once its signal handlers are installed, and stops cleanly on SIGINT, SIGTERM, SIGHUP, Ctrl-C, Ctrl-Break, console close, logoff or system shutdown, or on stdin closing with `--exit-on-stdin-close`. Logs go to stderr and to daily `takod.<date>.log` files (14 kept). Exit codes: 0 clean stop, 1 failure, 2 bad argument, 3 already running.

### 1.7 Settings and template schema - 2026-12-13 - see the step report for the commit - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (202 tests). Tests (crates/tako-config/tests/config.rs, 8): every schema default fits its own type, every seeded setting is declared with the seeded default and every non-template key is seeded; lookup precedence table (default, global, project over global, workspace over project, other workspaces ignored, agent over project for keys that allow agents, agent rows ignored for keys that don't, no project in context skips project rows) and from the database; readable messages for wrong type, out of range, unknown choice, duplicate list items, disallowed scope and unknown key; templates render, unknown variable, unclosed braces and missing values are errors, every variable has help, every built-in template renders; export then import is a no-op, and into an empty database recreates the same export; an import shows a dry-run diff, writes nothing until applied, then adds and updates; bad imports (version, setting value, enum, template variable, duplicate entry, unknown adapter, unknown field) name the problem and change nothing.
Notes: crates/tako-config/src/{schema,lookup,template,toml_io}.rs. `schema::SETTINGS`, `find`, `validate`; `lookup::resolve` (pure) and `lookup::get` with a `Context` (project, workspace, agent); `template::{VARIABLES, help, check, render}`; `toml_io::{export, export_file, plan_import, plan_file, apply}` with `ImportPlan::diff` and `is_noop`. tako-config depends on tako-core, tako-db, rusqlite, serde, serde_json, toml and thiserror; tako-db is now a workspace dependency.

### 1.6 Seeds and built-ins - 2026-12-13 - see the step report for the commit - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (195 tests). Tests (crates/tako-db/tests/seed.rs, 10): a new database has the 6 adapters, 6 work modes (order, plan approval, allow_code_changes), a template for every kind, 19 themes, keybindings in every context and the default settings; seeding twice adds nothing and changes no row; built-ins get the same ids on every install; seeding keeps edited rows and adds back deleted ones; reset restores an edited theme, work mode, setting, keybinding (turned back on), adapter and template, keeping the id and leaving other rows alone; reset refuses names Tako doesn't ship; a user row on a built-in's key wins; every theme has surfaces, text, accent, statuses, a 16-colour ANSI palette, fonts, sizes and radii; templates use only declared variables; switching the keybinding preset to mac and back keeps user rows.
Notes: data in crates/tako-db/seed/*.toml (compiled in), code in crates/tako-db/src/seed/{mod,data}.rs: `seed_builtins` (the daemon should call it at every start, from step 2.1), `reset(Builtin)`, `apply_keybinding_preset`, `keybinding_presets`, `TEMPLATE_VARIABLES`, `KEY_PRESET_SETTING`. New DbError variants Seed and NotBuiltin. tako-db now depends on serde, serde_json and toml (already workspace dependencies).

### 1.5 Session, messaging and log tables - 2026-12-13 - see the step report for the commit - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (185 tests). Tests (crates/tako-db/tests/sessions.rs, 15, plus 2 blob unit tests): exactly the data model's 29 tables (and tako-core's 29 id types), the 10 new ones STRICT with their updated_at trigger; every index the doc names with its columns, uniqueness and partial WHERE; every enum CHECK from tako-core (13 columns); a closed session frees its assignment and handle for a new live one, reopening it then is refused, tab seq stays unique; project-level sessions without an assignment, numbered per project; FTS search by summary and body, per session, column filter, bad syntax is an error, a failed insert leaves no index row, deleting a session removes its entries and index rows; zstd round trip for transcript bodies, terminal snapshots and bytes; activity seq 1..n, lower or equal seqs refused, seq never changes, 6 concurrent writers x 20 appends get 1..120 with no repeats; one delivery per message and recipient (Inbox included); sender set null, recipient blocks delete; task_note, check_run and approval session_id set null; a version 2 file upgrades.
Notes: migrations/0003_sessions.sql. `repo::session` (AgentSession, SessionStatusChange, TerminalSnapshot, FileClaim), `repo::message` (Message, Delivery), `repo::transcript` (`insert` with `NewEntry` compresses the body and fills the index in one write; `search`; `body`), `repo::activity` (ActivityLog with `append`, `next_seq`, `after`; DaemonInstance; EventConsumer). `tako_db::blob` (compress, decompress, and the `_str` forms). TaskNote, CheckRun and Approval gained `session_id` as their last field. New dependency zstd 0.13 (no default features); cargo deny passes.

### 1.4 Work tables - 2026-12-13 - see the step report for the commit - tag not pushed (see Open questions)
Verified: `cargo xtask ci` green locally (168 tests). Tests (crates/tako-db/tests/work.rs, 19): migrate to version 2 (and from a version 1 file), all 9 tables STRICT with their trigger, the doc's two indexes with their columns; every enum CHECK from tako-core (13 columns); round trips and defaults on all 9 tables; keys count up per project, a failed insert uses no number, the schema refuses any key but the next, keys and projects never change, task insert joins a caller's transaction (rollback gives numbers back); 6 writers on separate connections to one file, two projects interleaved: numbers 1..n with no gaps or repeats; task and work item dependencies refuse duplicates, self-edges and cycles; FK cascade (task, project), restrict (work mode, workspace, agent, task workspace, check run, project-level approval, dangling refs) and set null (agents, parent task, work item, assignment); unique keys; every CHECK. Negative checks: dropping the next_task_no raise fails 12 tests; running task insert without its transaction fails the concurrent test.
Notes: `repo::task::insert(conn, id, project_id, |key| Task {..})` takes the next key; `repo::write` runs a closure in BEGIN IMMEDIATE (or a savepoint inside a caller's transaction). Triggers back the keys: a task must take its project's next key, the insert raises next_task_no, key and project_id never change (`Constraint::Rule`). `task::add_dependency` and `work_item::add_dependency` refuse cycles (`DbError::DependencyCycle`) with a recursive CTE; `would_close_cycle` is public. `table_row!` fields can name their column (`approval_type ("type")`). `Assignment` is the task_workspace_agent row. No new dependencies.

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
- 2026-12-13 (2.1): Ismail changed the session line from 80% to 70% ("Change 80% to 70%, means only resume on existing session if context is less then 70%, create new session if context is 70% or more"): Reuse the session for the next step only while its context is under 70% of 500k, compacting first when it is at 50% or more; at 70% or more start a new session, with no compact. CLAUDE.md updated; the plan Doc still says 80%.
- 2026-12-13 (1.5): Ismail changed the session rule again ("Keep 500k", "Change the compact at 40% to 50% And new session at 80%"): Reuse the session for the next step while its context is under 80% of 500k; compact first when it is at 50% or more; start a new session at 80%.
- 2026-12-13 (1.2): Session table is exactly the data model's diagram, even where the lifecycle text implies more (see Open questions). Guards are passed in as facts (`Guards`), never looked up by tako-core; limits are stored as "at limit" so the default is cautious. When two edges share a status and event, the first whose guard holds is taken (QA failure: back to in_progress under the iteration limit, blocked at it). Retry needs retries under the limit; reassign needs retries at the limit. auto_merge goes in_review -> merging, skipping awaiting_approval.
- 2026-12-13 (1.2): docs/state-machines.md is generated by a test (`TAKO_BLESS=1 cargo nextest run -p tako-core` rewrites it) instead of adding insta; insta can come in with the parser steps.
- 2026-12-13 (1.2): Ismail: "Keep my picks" for the edges the data model leaves out. Task: clarifying -> backlog when the clarification is answered; blocked -> in_progress when the blocker is answered; done and cancelled -> archived; cancel from every status but done, cancelled and archived; merging -> blocked when a merge or final verification fails; an agent's blocker does not move the task (no in_progress -> blocked). Work item: blocked means the agent raised a blocker (in_progress <-> blocked), dependencies keep an item in todo; cancel from todo, in_progress, blocked and failed. Session: starting -> failed (launch error) and -> interrupted (shutdown); idle and waiting_approval -> failed (lost heartbeat); waiting_approval -> stopped; failed and interrupted -> closed on unassign or archive. These are not in the data model Doc yet.
- 2026-12-13 (1.1): Character rules the data model doesn't spell out, chosen so handles split unambiguously: code names and workspace short codes are a lower-case letter then lower-case letters, digits, '-' or '_' (at most 32 and 16); key prefixes are an upper-case letter then upper-case letters or digits (at most 10); task numbers are 1 or more with no leading zeros. Parsing is exact (no case folding).
- 2026-12-13 (1.1): agent.role is an enum (developer, tester, reviewer, planner, designer, custom), separate from project_role_default.role (planner, lead, developer, tester, reviewer) and task_workspace_agent.role (developer, tester, reviewer, lead), because the doc lists a different set for each column.
- 2026-12-13 (1.1): A handle always has a task key. A planner session with no task has no handle form in the data model yet; raise it if 5.1 needs one.
- 2026-12-13 (1.1): New workspace dependencies ulid 3 (default features off: no rand, no clock) and proptest 1 (dev only; default features off, std on: no fork or timeout).
- 2026-12-13 (2.1): Daemon choices: directories are Linux `$XDG_DATA_HOME/tako` (data), `$XDG_RUNTIME_DIR/tako` or `<data>/run` (socket), `$XDG_STATE_HOME/tako/logs`; macOS `~/Library/Application Support/Tako`, `<data>/run`, `~/Library/Logs/Tako`; Windows `%LOCALAPPDATA%\Tako`, `<data>\run`, `<data>\logs`, socket `\\.\pipe\tako-<user>`; `TAKO_HOME` puts everything under one directory. The single-instance lock is std's `File::try_lock` on `<data>/takod.lock` (the OS frees it when the process dies), with the pid in `takod.pid` for the message. Crash detection only classifies the previous daemon_instance row; marking that daemon's live sessions interrupted (stop_reason crash or shutdown) is left to the session steps (phase 3), which own sessions. Ids get their random part from std's per-process random hash keys (no rand dependency). In 2.1 the daemon writes daemon_instance directly from its one connection; the single writer and outbox come in 2.3. New dependencies: tokio (current-thread runtime, signals, timers), tracing, tracing-subscriber, tracing-appender, dirs, gethostname; tako-config is now a workspace dependency.
- 2026-12-13 (1.7): Settings choices: setting defaults live twice, in tako-config's schema and in tako-db's seed file (tako-db can't depend on tako-config), and a test keeps them equal. Scopes: automation.*, task.* and transcript.retention_days are global or per project; verify.command also per workspace; template.<kind> (which template name to use, default "default") also per agent; every other key is global only. Lookup skips rows at a scope the key doesn't allow. Ranges chosen where the doc gives none (e.g. max_retries 0 to 10, stall_minutes 1 to 1440, ui.font_size 11 to 16); theme and template names are checked as non-empty names only, not against the database. Template variables stay declared once in `tako_db::seed::TEMPLATE_VARIABLES`; tako-config adds help text and the renderer (`{{ name }}`, spaces allowed, unknown names and missing values are errors). TOML file: version = 1, a [settings] table of global settings (this is the "policy"), then [[cli_adapter]], [[work_mode]], [[template]], [[theme]], [[keybinding]], [[agent]]; JSON columns become TOML values; agents name their adapter by code and their manager by code name; only global templates and work modes, and no archived work modes, are exported. Import matches rows by the same natural keys as the seeds, adds and updates but never deletes, keeps is_builtin and archived_at, keeps stored JSON text when it means the same value, and gives new rows ids from the import time and an FNV hash of their key.
- 2026-12-13 (1.6): Seed choices: built-ins are matched by natural key (adapter code; global mode code; global template kind and name; theme name; keybinding context and keys; global setting key), and a user row on the same key wins over the built-in. cli_adapter and setting have no is_builtin column, so for them "built-in" means the key is in the seed file. Built-in ids are fixed (seed time 2026-12-13 plus an FNV hash of table and key). Themes: the 19 in the design's theme picker, with names as slugs (tako-dark, tokyo-night, ...); tokens hold display_name, family, colors (the design's CSS variables), terminal (background, foreground, cursor, 16 ANSI colours derived from the theme's terminal palette, since the design has no ANSI table), and shared fonts, sizes and radii. Keybindings: the table has no preset column, so the rows hold one preset at a time; keybindings.toml has shared bindings plus a vim and a mac preset, the new setting keys.preset ("vim") names the active one, and `apply_keybinding_preset` switches. Key notation: modifiers joined with "-" (cmd-k), spaces between sequence keys (g t), <leader> for keys.leader ("space"). Settings: automation defaults from the data model, the rest (48 keys) from the design's Settings screens, including verify.command = "make test" as the design shows. Templates: one "default" per kind, using only the variables in `TEMPLATE_VARIABLES`.
- 2026-12-13 (1.5): Schema choices the data model leaves open: transcript bodies are zstd, so the FTS5 index (transcript_fts) is contentless with contentless_delete, keyed by the entry's rowid and filled by `repo::transcript::insert`; entries are append-only (an update through the generic repo would not reindex). agent_session.seq is unique per assignment, and per project for project-level sessions (index on `ifnull(assignment_id, ''), project_id, seq`). A closed_reason needs a closed_at. message.to_ref is set exactly when to_kind isn't user; a message can't reply to itself. One delivery per message and recipient (`ifnull(recipient_session_id, '')`). activity_log.seq is unique, at least 1, must be above every stored seq (trigger) and never changes; deleting the newest entries would let a seq repeat, so pruning must only remove the oldest. FKs the doc gives no rule for are NO ACTION, so a project, agent, task, assignment or delivery recipient with sessions, messages or log rows can't be deleted until those go (decide in the daemon steps whether deletes archive instead). Extra indexes for foreign keys and lookups: agent_session (agent_id), (task_id); message (project_id, created_at), (task_id), (from_session_id), (reply_to_id); file_claim (session_id); session_status_change (session_id); task_note, check_run and approval (session_id).
- 2026-12-13 (1.3): Schema choices the data model leaves open: STRICT tables; created_at and updated_at default to the database clock in unix ms; the updated_at trigger sets now, never earlier than old + 1 ms, and only when an update leaves updated_at unchanged; a nullable column in a unique key is indexed as `ifnull(col, '')` so global rows (no project, no workspace) still clash; setting.scope_id is '' for global and must be set otherwise; workspace.color must be `#RRGGBB`; cli_adapter.resume_pattern is required when resume_strategy is capture; JSON columns must be valid JSON, and arrays or objects where the doc says so. Lists come back in insert order (rowid), since ids made in the same millisecond sort by their random part.
- 2026-12-13 (1.4): Schema choices the data model leaves open: FKs with no rule in the doc use SQLite's NO ACTION (refused at the end of the statement) instead of RESTRICT, so project and task deletes cascade whatever order SQLite visits the child tables. task_note, check_run and approval get their session_id column in 0003 (ALTER TABLE ADD COLUMN), because SQLite refuses every write to a table whose FK names a table that doesn't exist yet. Task keys are globally unique text; priority 0..4 (default 2), iteration, attempt and check_run.iteration are at least 1; a task can't be its own parent; an assignment's unassigned_at and unassigned_reason are set together or not at all; criteria_json and options_json are JSON arrays; extra indexes on FK columns and a queue index (status, priority, queued_at). A closed assignment keeps its (task_workspace, agent) row, so re-assigning the same agent reopens it. Not enforced in SQL (the daemon checks): one lead per task workspace, a task workspace's workspace in the task's project, a work item's task workspace in its task.
- 2026-12-13 (0.1): The gate tools are cargo-nextest and cargo-deny 0.22; CI installs them with taiki-e/install-action. xtask has no dependencies.

- 2026-12-13 (2.2): deny.toml allows 0BSD (no conditions at all); it arrives with interprocess (doctest-file, recvmsg).
- 2026-12-13 (2.2): A same-user process can connect as `Caller::User` (same-uid processes can't be told apart over the socket). Privileged methods added later must not rely on `Caller` alone to keep agents out; the token check runs only at hello, so later steps may drop agent connections when their session closes.

## Open questions

<!-- Anything a later step must resolve. -->
- docs/PLAN.md is not in the repo yet. Every step prompt says to read it there. Until it lands, sessions read the plan from the Claude Doc "Tako build plan".
- docs/data-model.md (named in CLAUDE.md) is not in the repo, and the repo is public. Ismail agreed steps read the Claude Doc "Tako data model and agent flow" instead (1.1 did).
- Step tags: pushing the `step-0.1` tag from the build session was refused with HTTP 403, so no step tags are on the remote yet. Ismail can push tags himself or say to drop them; until then, sessions skip tagging and note it here.
- Mac numbers for ADR 0002 (needed before phase 3): run `cargo run --release -p stack-spike -- --cold-start 10` and `-- --bench` on Ismail's Mac (window in front; built-in display and a 60 Hz display if available), plus the manual checks listed in the ADR, and add the results to docs/adr/0002-stack.md. Windows numbers come from the spike workflow only until someone runs it on a Windows laptop.
- Possible budget misses, raised before phase 3: (1) cold start p50 was 425 to 604 ms on the macOS CI runner (budget 400 ms; Linux and Windows were 74 to 147 ms); (2) key to frame p95 was 17 to 18.5 ms on the macOS and Windows runners and 15 to 17 ms on the Linux VM (budget 16 ms; draw time is about 1 ms, so it is frame pacing). Runners are VMs without a real GPU. If the Mac numbers confirm either, Ismail decides whether to change the budget or plan the work before step 3.1.
- License: crates are `publish = false` with no license field; deny.toml ignores private crates. Choose a license before 8.5.

## Follow-ups and known issues

- CLI adapter regexes and transcript paths in crates/tako-db/seed/cli_adapters.toml are first guesses, each marked "verify in 3.3"; step 3.3 checks them against real installs.
- The design has leader keys for the Usage, Activity, Projects, Agents and Settings screens and the session switcher, but keybinding.context has no value for them, so they aren't seeded. Decide in phase 6 whether to add contexts (a tako-core enum and migration change).
- On a crash or a stop, live sessions are not yet marked interrupted (stop_reason crash or shutdown); the session steps in phase 3 add this on top of `lifecycle::start` and `lifecycle::stop`.
- verify.command defaults to "make test" globally (the design's value); most workspaces will need their own value.

- 9 panes streaming at 60 fps is not measured yet (the spike has one pane by scope; one pane draws in about 1 ms). Measure in 3.1 (10-session load test) and 7.6, gate in 8.3.
- Real key-to-glass latency (OS input path included) is not measured; the spike dispatches keys inside GPUI.
