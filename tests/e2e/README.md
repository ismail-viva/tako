# End-to-end scenarios

Each `*.toml` file in this folder is one scenario; `scripts/` holds the
fake agent scripts they use. Run one with `cargo xtask e2e <name>` (the file
name without `.toml`), all of them with `cargo xtask e2e all`, and list them
with `cargo xtask e2e --list`. The runner uses the nextest `e2e` profile in
`.config/nextest.toml`; scenarios also run in the normal test suite.

Step 0.3 has the skeleton: a scenario starts fake agents (`[[agent]]`) as
child processes and checks their output, transcript lines and exit. The
executor is `crates/tako-fake-agent/tests/e2e_scenarios.rs`. From step 5.6
scenarios also start the daemon and drive the `tako` CLI, and the suite joins
`cargo xtask ci`.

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
