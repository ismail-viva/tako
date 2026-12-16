# Using Tako

Tako runs a team of coding agents (Claude Code, Codex, Gemini and others) on your tasks. You
describe what you want, a planner agent turns it into a plan, builder agents do the work in
their own git worktrees, tester and reviewer agents check it, and you approve before anything
is merged.

Three parts work together:

- `takod`, the daemon. It owns every agent's terminal session and the SQLite database, and
  keeps running when the app is closed.
- `tako`, the CLI. You use it to set up projects; agents use it to report back.
- The Tako app, the desktop window this guide is about. It starts `takod` if it isn't running.

The screenshots below are from a real run of the app against `takod`, with Tako's scripted test
agents playing the team (that is why several tasks share one title).

## Get started

Build from source (Rust stable, see rust-toolchain.toml), then start the app:

```sh
cargo build --release
./target/release/tako-app
```

Set up a project and its repos with the CLI (see [the CLI walkthrough](cli-walkthrough.md) for
the whole story):

```sh
tako project create name=Shop key_prefix=SHOP
tako workspace add --project SHOP --name Backend --short-code be ~/code/shop-api
tako config import team.toml      # your agent CLIs and agents
tako task new --project SHOP "Add CSV export to the reports page"
```

## Dashboard

![Dashboard](screenshots/dashboard.png)

The Dashboard (Ctrl+1) is the overview of the current project: what needs you, what is in
progress, what is queued and what finished lately. The right panel lists live agent sessions
and recent activity. Use j and k (or the arrows) to move, Enter to open a task, and A to show
only active tasks. With a task selected, a approves its waiting approval.

## Tasks

![Tasks board](screenshots/tasks.png)

Tasks (Ctrl+3) shows every task by stage: backlog, clarifying, queued, planned, in progress,
testing, awaiting approval and done. Switch between Board and List with v, filter with /, and
drag queued cards (or use the queue keys) to change what starts next.

![Task detail](screenshots/task-detail.png)

Enter opens a task: its goal, scope, acceptance criteria, definition of done, dependencies and
work items, with who is doing what. a launches the task's agents, s opens a shell in one of
its worktrees and Esc goes back.

## Needs you

![Needs you](screenshots/needs-you.png)

Needs you (Ctrl+2) is one list of everything waiting on you, oldest first: plans to approve,
questions from agents, permission prompts, finished work to review, blockers and failures. The
sidebar badge and the Go menu show how many are waiting.

Pick one with j and k and decide it right there:

| Key | Does |
| --- | --- |
| a | Approve, allow once, send your answer, or acknowledge |
| c | Ask for changes (write feedback first) |
| x | Reject or deny |
| 1, 2 | Use one of the agent's suggested answers |
| n | Write feedback or an answer (Enter stops, Ctrl+Enter sends) |
| Enter | Open the task |

Your decision goes to the agent that asked, and it carries on.

![Approved](screenshots/needs-approved.png)

Here the review was approved with a: Tako merged both repos, ran the verify commands and
marked SHOP-1 done.

## Sessions

![A session's terminal](screenshots/sessions-terminal.png)

Every agent runs in its own terminal. Pick a session in the palette (Ctrl+K, then its name,
like atlas@SHOP-1) to open its terminal on the Sessions screen (Ctrl+4). You watch it live,
and nothing you press reaches the agent until you start typing.

| Key | Does |
| --- | --- |
| i | Type into the session (every key goes to the agent) |
| Ctrl+Space | Stop typing |
| w | Switch between watching (read-only) and attached |
| / | Search the terminal, scrollback included (Enter next, Shift+Enter previous) |
| x | Detach the pane |
| Ctrl+C, Ctrl+V | Copy the selection, paste into the session (Cmd on a Mac; while typing, Ctrl+C goes to the agent) |

Drag to select and the text is copied when you let go. The mouse wheel scrolls back through
the output, and Ctrl+click (Cmd+click on a Mac) opens a link. Here the session runs vim, with
"header" found twice.

## Command palette

![Command palette](screenshots/palette.png)

Ctrl+K (Cmd+K on a Mac) finds any screen, task, session or command by name and shows its
shortcut. Keys follow the vim preset by default; a Mac preset is included too.
