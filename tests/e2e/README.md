# End-to-end scenarios

Each `*.toml` file in this folder is one scenario; `scripts/` and `agents/`
hold the fake agent scripts they use. Run one with `cargo xtask e2e <name>` (the file
name without `.toml`), all of them with `cargo xtask e2e all`, and list them
with `cargo xtask e2e --list`. The runner uses the nextest `e2e` profile in
`.config/nextest.toml`; scenarios also run in the normal test suite.

Step 0.3 has the skeleton: a scenario starts fake agents (`[[agent]]`) as
child processes and checks their output, transcript lines and exit. The
executor is `crates/tako-fake-agent/tests/e2e_scenarios.rs`. From step 5.6
scenarios with `kind = "daemon"` start a real `takod`, drive the `tako` CLI and
check the database; their runner is `crates/tako-daemon/tests/e2e.rs`, and the
suite is the `e2e` step of `cargo xtask ci`.

```toml
description = "What the scenario shows"

[[agent]]
script = "scripts/my-agent.toml"      # relative to this folder
args = ["--session-id", "s1"]         # extra fake agent arguments
input = ["first line", "y"]           # stdin lines, sent up front
expect_exit = 0                       # or expect_crash = true
expect_stdout = ["Session ID: s1"]    # each must appear in stdout
expect_stderr = []                    # each must appear in stderr
expect_transcript_lines = 2           # claude_jsonl lines across all sessions
timeout_secs = 30                     # default 30
```

## Daemon scenarios

`workflow_two_repos.toml` is the example: one task across two repos on the workflow engine,
with three scripted agents in `agents/` (`flow-*.toml`). A daemon scenario has `kind = "daemon"`,
`time_limit_secs` (default 180), `[[repo]]` temp git repos with their first
files, `[files]` written into the run's folder, and `[[step]]`s run in order:

```toml
[[step]]
tako = ["task", "new", "--project", "SHOP", "Add CSV export"]  # the CLI, as you
[[step]]
wait = "SELECT lifecycle_state FROM task WHERE key = 'SHOP-1'"  # polled, read-only
equals = "in_progress"                                   # columns by space, rows by \n
timeout_secs = 60                                        # default 60
[[step]]
gate = "build"          # creates $GATES/build, which a `wait_file` step waits for
[[step]]
restart = true          # stops takod cleanly and starts it again
[[step]]
decide = "SELECT id FROM approval WHERE status = 'pending'"  # approval.decide over RPC
decision = "approve"
[[step]]
git = { repo = "be", args = ["show", "main:src/x.rs"] }
expect_stdout = "..."
[[step]]
create_agent = { code_name = "lyra", name = "Lyra", role = "reviewer", rank = 2 }  # agent.create
cli_adapter = "SELECT id FROM cli_adapter WHERE code = 'fake-lyra'"           # its CLI's id
[[step]]
feed = true             # activity.feed shows every activity_log entry, newest first
[[step]]
rpc = "task.move"       # a user RPC by name, as the app calls it (task.move, task.configure,
params = { id = "SHOP-1", action = "approve" }  # workflow_mapping.set, stage.action)
# a string param that starts with `SELECT ` is replaced by that query's result
```

## Workflow engine scenarios (step 13.1)

`workflow_two_repos.toml` runs one task on the workflow engine across two repos with
the agents in `agents/flow-*.toml`: AI intake, your Inbox approval, both tracks in
parallel on the built-in Generic workflow, a handoff at every change of agent, a failed Test
sent back to Build and retried, Test and Validate as one group, one session per task + workspace + agent, and delivery merging both repos
after your merge approval. `workflow_inheritance.toml` needs no agents: it checks
which level picks each task workspace's workflow (source, workspace, project, then
the task type's global default) as mappings are added. Neither touches the network:
tasks come from the project's manual source.

`workflow_profiles.toml`, `workflow_groups.toml` and `workflow_messaging.toml` run workflows with
a graph per profile, with the one agent script `agents/graph.toml`: a run keeps the profile it
started on, walks that profile's graph and starts each session on its agent's model for it; the
stages of a group run in one session with a Continue note between them; and the workflow's edges
decide who an agent may message.

Set `TAKO_E2E_KEEP=<dir>` to copy a failed run's folder (with `tako.db` and takod's
log) there.

Placeholders: `$TAKO`, `$FAKE`, `$DIR`, `$AGENTS`, `$GATES` and
`$REPO_<name>`. When a step fails the runner prints the tasks, work items,
sessions, checks, approvals, recent activity, each repo's history and takod's
log. Fake agent scripts can branch with `label` and `goto`
(`if_input_contains`), and use `wait_file` and `write_file`.
