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
`TAKO_TASK`, `TAKO_WORKSPACE`, `TAKO_WORKTREE_MODE` and `TAKO_TOKEN` (32 random bytes per launch; only its sha-256 is stored in
`agent_session.token_hash`).

## Launch instructions

A fresh task session gets the `launch` prompt template (the project's own before the global one),
rendered with the agent, task, workspace and session. The agent's own rules fill
`{{agent.instructions}}`; shared rules belong in the template, per-agent rules on the agent.
Work modes are gone: migration 0015 replaced `{{work_mode.name}}` and
`{{work_mode.instructions}}` in your templates with the Standard mode's text, and importing an
older config file does the same. That text opens the prompt of a workflow
stage; `orchestrator::brief` adds the workflow, the stage, earlier results and how to finish. The
prompt is a stored message (`message.kind` = `prompt`): it is pasted whole once the CLI is idle, and
Enter follows only when the CLI has taken the paste in, because CLIs drop an Enter that arrives with
a long paste. A daemon restart, a relaunch without a conversation and a cleared conversation all
send it again. Resumed sessions keep their conversation and get no instructions.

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

## Transcripts (step 3.4)

While a session runs, the daemon copies its CLI's transcript into `transcript_entry` (with the
summary and body indexed in `transcript_fts`) and reports each batch on the `transcript` topic.

- `transcript_locator` says where the file is. Placeholders: `{resume_token}` (the session's
  CLI id; `*` when none is known yet), `{cwd_slug}` (the working directory with every character
  but ASCII letters and digits turned into `-`), `{project_hash}` (sha256 hex of the working
  directory), a leading `~/` for the home directory, and `*` and `**` (any directories) in path
  parts. `..` and unknown placeholders are refused. Of the files that match, the newest one
  written since the session started (5 s slack) that no other session has taken is used, so a
  claude session after `/clear` finds its new file. The path found is kept on the session.
- `claude_jsonl` and `codex_jsonl` are read line by line from `transcript_offset` (bytes), only
  whole lines; a half-written last line waits. Lines that aren't JSON, or are over 16 MiB, are
  skipped.
- `gemini_json` is one document rewritten as the chat grows: `transcript_offset` counts the
  messages stored, and the last message is stored only when the file has been still for 2 s or
  the session ends.
- `pty_only` (opencode, omp, pi): each time the session goes idle, the screen's text above the
  last line that matches `idle_pattern` is compared with the last cut and what's new is stored
  as one `assistant_text` entry. Best effort: a TUI that redraws can repeat text, and a daemon
  restart may store one repeat.
- Kinds: user prompts `user_input`, CLI-injected context `system`, replies `assistant_text`,
  reasoning `thinking`, tool use `tool_call` (with tool name and file path), its output
  `tool_result` (`error: ...` when it failed), API errors `error`, compaction `summary`.
  Summaries are one line of at most 200 characters; bodies are cut at 256 KiB.
- Tokens: claude, the message's input, cache and output tokens once per message; codex, each
  `token_count` event as a `system` entry; gemini, each message's total.
  The model and the split into input, cache write, cache read and output are stored with them when
  the CLI gives them; Usage prices them from there.
- `transcript.query` (Watch mode, `tako log`) and `transcript.usage` (Usage) are user-only; to
  follow, subscribe to `transcript` and query again with `after`.

The transcript fixtures in `tests/fixtures/transcripts/` are reproductions of each format, not
recordings; check them against a real file before relying on a field.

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
