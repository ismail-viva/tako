# CLI adapters

Step 3.3. One `cli_adapter` row per agent CLI (seeded in `crates/tako-db/seed/cli_adapters.toml`)
drives claude, codex, gemini, opencode, omp and pi the same way. Code: `crates/tako-adapters`
(render, detect, resume) and `crates/tako-daemon/src/session/{launch,actor}.rs`.

## Commands

- `launch_cmd` and `resume_cmd` are split into words once, like plain shell words and quotes
  (`'...'`, `"..."` with `\"` and `\\`, `\x` outside quotes) and nothing more. `;`, `|`, `$()`,
  backticks, globs and `~` stay text: the program runs from argv, never through a shell.
- Placeholders `{resume_token}` and `{model}` are filled in after the split, so a value is always
  inside one argument. Any other placeholder is refused when the adapter loads.
- Values are checked before use: a resume token is 1 to 128 of `A-Z a-z 0-9 _ . : -` and doesn't
  start with `-` (so it can't become a flag); a model also allows `/` and `@`.
- `agent.model` is appended as `--model <model>` unless the command uses `{model}`.
  `agent.extra_args` is split the same way and appended; it may not use placeholders.

## Environment

Every session gets every `TAKO_*` variable, empty when it has no value, so none leaks in from the
daemon's own environment: `TAKO_SOCKET`, `TAKO_SESSION_ID`, `TAKO_HANDLE`, `TAKO_AGENT`,
`TAKO_TASK`, `TAKO_WORKSPACE`, `TAKO_WORKTREE_MODE`, `TAKO_WORK_MODE` and `TAKO_TOKEN` (32 random
bytes per launch; only its sha-256 is stored in `agent_session.token_hash`).

## Launch instructions

A fresh task session gets the `launch` prompt template (the project's own before the global one),
rendered with the agent, task, workspace and session. The work mode's instructions are rendered
first, so they may use template variables too, and fill `{{work_mode.instructions}}`; the
agent's own rules fill `{{agent.instructions}}`. The data model has no separate shared rule-set
table: shared rules live in the work mode, per-agent rules on the agent. The text is delivered as
a paste once the CLI is first idle. Resumed sessions get no instructions (step 3.5 adds a recap).

## Detection

The session actor reads the visible screen every 200 ms once new output has been quiet for
800 ms (an agent at work keeps printing a spinner or timer).

- `clear_pattern`: more matches on screen than last time means the conversation was cleared. A
  running or idle session closes (`cleared`) and the next tab (seq + 1) opens on the same process
  with the same token, no resume token, and goes straight to running.
- `permission_pattern`: more matches than last time means a new prompt. A running session moves
  to `waiting_approval` and a pending `permission` approval is created (title: the handle and the
  matched line; body: the last 12 screen lines). Typing into the session answers it: the session
  runs again and the approval is `answered`. Deciding approvals from the app comes in step 4.5.
- `idle_pattern`: matched against the last 8 non-blank lines only. A running session moves to
  `idle`; queued lines are delivered then.
- `resume_pattern` (capture strategy): read as soon as it shows, the last match's first group,
  stored as `agent_session.resume_token` if it passes the token check.

Patterns compile with size limits; the regex engine is linear-time, so no pattern can hang an
actor.

## Resume

- `flag` (claude, omp, pi): Tako picks a v4 UUID when the session opens and passes it to
  `launch_cmd`; a relaunch runs `resume_cmd` with it. A session whose conversation was cleared
  has no id of its own, so it starts fresh under a new one.
- `capture` (codex, gemini, opencode): a relaunch runs `resume_cmd` with the captured id, or
  `launch_cmd` when none was captured.
- `none`: always `launch_cmd`; step 3.5 pastes a recap.

`interrupt_keys` (Esc, Enter, Tab, Space, Backspace, Ctrl-A to Ctrl-Z) become the bytes typed by
`Registry::interrupt`; urgent delivery uses them in step 4.2.

## What is verified against real CLIs

| Adapter | Installed here | Verified | Not yet verified |
| --- | --- | --- | --- |
| claude | 2.1.346 | `--session-id <uuid>`, `--resume <id>` and `--model` exist (`claude --help`, 2026-12-14) | idle, permission and clear patterns on a live screen; transcript path |
| codex | no | | everything |
| gemini | no | | everything |
| opencode | no | | everything |
| omp | no | | everything |
| pi | no | | everything |

The screens in `tests/fixtures/cli/` are reproductions written from each CLI's known prompt text,
not recordings: no live agent session was run while building this step, because that would sign
in and spend usage on a real account. Every seeded pattern still carries its "verify in 3.3"
note in the seed file. To verify one, run the CLI in Tako on a machine where it is installed,
attach, save the screen text over the fixture, and fix the pattern if the fixture test fails.
