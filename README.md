# Tako

**A desktop app that runs a team of AI coding agents on your tasks, and asks you before anything lands.**

You describe the work. Tako works out what kind of task it is and which repos it touches, runs it
through a workflow you control (analyze, build, test, review, validate...), gives every agent its
own terminal and git worktree, and stops at the approval gates you choose. Nothing is merged into
your branches until the gates pass.

Tako drives the agent CLIs you already use (Claude Code, Codex, Gemini and others) and looks the
same on macOS, Windows and Linux.

![Tako's task board, dark theme](docs/screenshots/tasks.png)

## Contents

- [Highlights](#highlights)
- [How it works](#how-it-works)
- [Install](#install)
- [Quick start](#quick-start)
- [Core concepts](#core-concepts)
- [The task lifecycle](#the-task-lifecycle)
- [Walkthrough: one manual task from request to merge](#walkthrough-one-manual-task-from-request-to-merge)
- [Approval gates](#approval-gates)
- [Configuring workflows](#configuring-workflows)
- [Task sources](#task-sources)
- [Settings you will reach for](#settings-you-will-reach-for)
- [CLI reference](#cli-reference)
- [Known limitations](#known-limitations)
- [Documentation](#documentation)
- [Development](#development)

## Highlights

- **A real team, not one chat.** Planner, developer, tester and reviewer agents, each in its own
  live terminal you can watch, type into, split side by side or read as a transcript.
- **Workflows you own.** Eight built-in workflows (Standard, TDD, Bug Fix, Debug, Refactoring, PR
  Review, Quick Task, Generic), a stage builder and a graph view. Every publish is a new version,
  and running tasks keep the version they started on.
- **Many repos per task.** A task can span several workspaces (git repos). Each gets its own
  track through its own workflow, in parallel, and delivery merges them in dependency order.
- **Tasks from where they already live.** Manual entry, GitHub, GitLab, Slack and Planio. An
  intake agent proposes the type, repos, workflow, agents, priority and acceptance criteria, and
  you review it in the Inbox.
- **You decide what needs you.** An Inbox review before work starts, Human Approval stages inside
  a workflow, a merge approval before delivery, and verification, health check and deploy steps
  after it.
- **Keyboard first, mouse friendly.** Every action has a key (Vim preset, or a Mac preset), a
  command palette on Ctrl+K, and a status bar that shows the keys for the current screen.

| | |
|---|---|
| ![Inbox: reviewing intake's proposal](docs/screenshots/inbox.png) | ![Task detail](docs/screenshots/task-detail.png) |
| ![Needs you](docs/screenshots/needs-you.png) | ![Four agent sessions side by side](docs/screenshots/sessions-split.png) |
| ![Dashboard](docs/screenshots/dashboard.png) | ![Settings: Automation](docs/screenshots/settings.png) |

## How it works

```
 ┌───────────────┐   JSON-RPC over a local socket   ┌───────────────────────────────┐
 │ Tako app      │ ◄──────────────────────────────► │ takod (daemon)                │
 │ (GPUI)        │                                  │  SQLite database              │
 └───────────────┘                                  │  scheduler, intake, delivery  │
 ┌───────────────┐                                  │  git worktrees and merges     │
 │ tako CLI      │ ◄──────────────────────────────► │  one terminal per agent ──────┼──► claude, codex, gemini...
 │ (you, agents) │                                  └───────────────────────────────┘    (each in its worktree)
 └───────────────┘
```

- **`takod`** owns every agent's terminal session and the database, and keeps running when the
  app is closed. The app starts it if it isn't running.
- **The Tako app** is the desktop window: board, Inbox, Needs you, sessions, settings.
- **`tako`** is the CLI. You use it to set up projects; agents use it inside their sessions to
  report back (`tako intake submit`, `tako stage done`, `tako send`...).

The stack and its trade-offs are in [ADR 0002](docs/adr/0002-stack.md); the workflow engine is in
[ADR 0003](docs/adr/0003-workflow-engine.md).

## Install

Tako is built from source for now.

**You need**

- Rust 1.100 (the exact toolchain is pinned in `rust-toolchain.toml`; `rustup` picks it up).
- On Linux: `libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libfreetype-dev libfontconfig-dev`
  (Debian and Ubuntu names) and a Vulkan driver.
- At least one agent CLI on your `PATH`, signed in (for example `claude`).
- For GitHub or GitLab sources: the `gh` or `glab` CLI, signed in.

**Build and run**

```sh
git clone https://github.com/ismail-viva/tako
cd tako
cargo build --release
./target/release/tako-app        # the app; it starts takod for you
```

The build also gives you `target/release/takod` and `target/release/tako`. Put `target/release`
on your `PATH` so agents can call `tako`.

## Quick start

```sh
# 1. A project and its repos (one workspace per git checkout)
tako project create name=Shop key_prefix=SHOP
tako workspace add --project SHOP --name Backend  --short-code be ~/code/shop-api
tako workspace add --project SHOP --name Frontend --short-code fe ~/code/shop-web

# 2. Your agent CLIs and agents (docs/cli-walkthrough.md shows a full team.toml)
tako config import team.toml

# 3. How each repo proves a change works (run as argv, never through a shell)
tako config set verify.command "cargo test" --workspace be
tako config set verify.command "npm test"   --workspace fe

# 4. Turn on the workflow engine for this project
tako config set automation.workflow_engine true --project SHOP

# 5. Ask for something
tako task new --project SHOP "Add CSV export to the reports page"
```

Then open the app: the task shows up in the **Inbox** once intake has looked at it. The
[walkthrough](#walkthrough-one-manual-task-from-request-to-merge) takes it from there. Projects,
workspaces and agents can also be set up in the app (the Projects and Agents screens).

## Core concepts

| Term | Meaning |
| --- | --- |
| **Project** | A product or effort, with a key prefix (`SHOP`) that names its tasks (`SHOP-12`). |
| **Workspace** | One git repo in a project, with a short code (`be`), a base branch and a `verify.command`. |
| **Agent** | A configured teammate: a role (planner, developer, tester, reviewer...), an agent CLI, a model, rules and permissions. Agents are global; each project picks who it tries first. |
| **Task** | One piece of work, with a **type** (Feature, Bug Fix, Debug, Refactor, Hotfix, Code Review, Documentation, Test, Chore, Research or your own), a **source** and one or more workspaces. |
| **Lifecycle state** | Where the task is on the board: one of eight columns (below). |
| **Workflow** | A versioned graph of **stages** (Analyze, Plan, Build, Test, Review, Validate, Fix, Human Approval...) with roles, retries, optional stages and pass or fail transitions. |
| **Run and track** | When a task starts it gets a run with one **track** per workspace. Each track walks its own workflow version. |
| **Session** | An agent's terminal for one task + workspace + agent. That agent's later stages reuse it; a different agent gets a written handoff. |
| **Delivery** | What happens once every track is done: merge approval, merge and verify, health check, deploy, release tag, cleanup. |

## The task lifecycle

Every task sits in one of eight columns. Workflow stages show on the card (one chip per workspace)
and never become columns of their own.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Inbox: created (manual or a source)
    Inbox --> Ready: you approve (a)
    Inbox --> Backlog: you defer (b), or intake has questions
    Backlog --> Ready: you approve (a)
    Ready --> Backlog: you take it off Ready
    Ready --> InProgress: the first stage starts
    InProgress --> AwaitingApproval: every track done, merge approval waits
    AwaitingApproval --> InProgress: you request changes (c)
    AwaitingApproval --> Done: approved, merged, verified, delivered
    InProgress --> Blocked: a stage fails for good
    AwaitingApproval --> Blocked: delivery fails
    Blocked --> InProgress: you resume (u) or retry (r)
    Inbox --> Archived: reject (x) or duplicate (d)
    AwaitingApproval --> Archived: you reject (x)
    Done --> Archived
```

| Column | What it means | Who moves it on |
| --- | --- | --- |
| Inbox | New, waiting for your review of intake's proposal | You |
| Backlog | Parked, or intake needs an answer only you have | You |
| Ready | Approved and queued; starts when its dependencies are done and there is capacity | Tako |
| In Progress | Stages are running on one or more tracks | Agents and Tako |
| Awaiting Approval | Every track is done; the merge approval waits for you | You |
| Blocked | A stage or delivery failed and needs a decision | You |
| Done | Merged, verified and delivered | Tako |
| Archived | Rejected, cancelled, a duplicate, or old done work (kept for a week) | |

## Walkthrough: one manual task from request to merge

This follows one task through the workflow engine with every gate on, as you see it in the app.
The same story runs headless in CI as `cargo xtask e2e workflow_two_repos`.

### 1. Turn on the workflow engine

New tasks use the workflow engine when `automation.workflow_engine` is on; it is off by default.
Switch it in **Settings › Automation** (`g` switches the scope between Global and the current
project), or:

```sh
tako config set automation.workflow_engine true --project SHOP
```

Tasks created before the switch finish on the older fixed pipeline.

### 2. Create the task

In the app, Ctrl+N (Cmd+N on a Mac) opens the New task form. From the CLI:

```sh
tako task new --project SHOP "Add CSV export to the reports page"
#   --workspace be --workspace fe   pick the repos yourself (else intake picks)
#   --priority 1                    0 is urgent, 4 is low
#   --after SHOP-7                  wait for another task first
```

Manual tasks come from the project's **manual source**, which never approves a task by itself, so
a manual task always waits for your review.

### 3. Intake proposes, the Inbox shows it

The project's planner agent runs **intake** and answers with `tako intake submit`: the task type,
the workspaces (with a reason for each), the workflow and agents per workspace, acceptance
criteria, priority, dependencies, open questions and its confidence.

- Open questions or low confidence send the task to **Backlog**, marked *Needs info*.
- Otherwise it lands in the **Inbox**, marked *Ready to review*.

Open the Inbox (under Tasks in the sidebar). The review card shows the proposal, and each value
carries a chip saying where it came from: **AI** (hover for the reason), **Inherited** (and from
which level) or **Override** (your change).

### 4. Gate 1: review it in the Inbox (manual)

| Key | Does |
| --- | --- |
| `e` | Edit the setup: type, priority and, per workspace, the workflow, the workspace it waits for and the agents by role. `←` `→` change a value; `Backspace` resets an override. |
| `a` | Approve: the task moves to **Ready** (this also answers intake's open questions) |
| `b` | Send it to **Backlog** |
| `x` | Reject it (asks first) |
| `d` | Archive it as a duplicate (asks first) |
| `Enter` | Open the task |

Before you approve, check that every workspace has agents for the roles its workflow needs (see
[Known limitations](#known-limitations)). A workflow you pick here applies to this task only; it
never changes the shared workflow.

### 5. Ready, then In Progress (automated)

The scheduler opens a run with one track per workspace, each on the workflow version it
[resolves to](#how-a-task-picks-its-workflow). It starts stages within the limits:
`automation.max_active_stages` across all projects, each agent's live-session limit, one active
stage per track, and one task at a time in a shared worktree. The first stage moves the task to
**In Progress**.

Each stage runs in the agent's session for that task and workspace. The agent gets the outputs of
earlier stages (and a handoff note when the agent changes) and finishes with:

```sh
tako stage done "Endpoint added and tested" [--result NAME] [--artifact PATH]
tako stage fail "The empty report has no header row"
```

A failed stage retries, follows its fail transition (for example Test back to Build, up to the
loop limit) or blocks the task.

### 6. Watch and steer

- **Task detail › Runs** (`Enter` on a task, then `2`): one lane per workspace with its stages,
  agents, times, inputs, outputs, attempts and handoffs. `r` retries a stage, `Shift+R` gives it
  to another agent, `x` skips an optional stage and `u` resumes a blocked track. Tako asks first
  when that would stop a running attempt.
- **Sessions** (Ctrl+4): every agent's live terminal. `i` types into one, `w` shows its
  transcript.
- **Needs you** (Ctrl+2): agents' questions and permission prompts, as they come.

### 7. Gate 2: Human Approval stages (inside a workflow)

A workflow can stop a track at a **Human Approval** stage, for example between Review and
Validate (in the graph view, `a` adds one after a box). The track waits there and the stage shows
as *manual* in Runs. Read [Known limitations](#known-limitations) for how such a stage can be
passed today.

### 8. Gate 3: the merge approval (manual, or automated)

When every track is done, Tako opens a delivery run. With `automation.auto_merge` off (the
default) the task moves to **Awaiting Approval** and a merge approval appears in **Needs you**.
The Delivery tab (`3` or `d` in task detail) lists each workspace's branch, checks and merge.

| Key in Needs you | Does |
| --- | --- |
| `a` | Approve: delivery goes on |
| `n`, then `c` | Write feedback, then request changes: a new run starts and the task goes back to In Progress |
| `x` | Reject: the task is archived |

With `automation.auto_merge` on, this gate is skipped and delivery goes straight on.

### 9. Delivery (automated)

For each workspace, in dependency order, Tako merges the task branch into its default branch in a
short-lived worktree and runs `verify.command` there. Only when **every** workspace merged and
verified do the default branches move. Then, where set:

1. `delivery.health_command` runs in each repo,
2. `delivery.deploy_command` runs (with `TAKO_DEPLOY_ENV` from `delivery.deploy_env`),
3. `delivery.release_tag` goes on each merge commit (`{key}` is the task key),

and only after all of that succeeded are the worktrees and merged branches cleaned up and the
task moved to **Done**. Any failure blocks the task with every branch and worktree left as it was,
and a failure item appears in Needs you.

## Approval gates

| Gate | Where you decide | Manual or automated | Controlled by |
| --- | --- | --- | --- |
| Intake review | Inbox: `a`, `b`, `x`, `d` | Manual for manual tasks; automated for a source with auto approve | The source's auto approve policy |
| Intake questions | Inbox or Backlog: edit (`e`), then approve | Manual | Intake's confidence and open questions |
| Agent permission prompts | Needs you: `a` allow, `x` deny | Manual | The agent's permissions |
| Human Approval stage | Runs tab | Manual (see limitations) | The workflow |
| Merge approval | Needs you: `a`, `c`, `x` | Manual by default, automated with auto merge | `automation.auto_merge` |
| Verification | none | Automated, blocks on failure | `verify.command` per workspace |
| Health check, deploy, release | none | Automated when set, blocks on failure | `delivery.health_command`, `delivery.deploy_command`, `delivery.release_tag` |

A hands-off task: a source with auto approve, a workflow without Human Approval stages, and
`automation.auto_merge` on. A fully supervised one: manual entry, a Human Approval stage, and auto
merge off.

## Configuring workflows

### Built-in workflows

| Workflow | Stages | Default for |
| --- | --- | --- |
| Standard Development | Analyze → Plan → Build → Test → Review → Validate (a failed Test or Review goes back to Build) | Feature |
| TDD | Analyze → Generate Tests → Build → Test → Fix (optional) → Review | Test |
| Bug Fix | Analyze Bug → Reproduce → Generate Regression Test → Fix → Test → Review (optional) | Bug Fix |
| Debug | Analyze → Reproduce → Investigate → Fix → Validate | Debug |
| Refactoring | Analyze → Plan → Build → Test → Review | Refactor |
| PR Review | Analyze Changes → Review Code → Run Checks (optional) → Generate Feedback → Human Approval (optional) | Code Review |
| Quick Task | Analyze → Build → Test (optional) → Validate | Hotfix, Documentation, Chore, Research |
| Generic | Analyze → Build → Test → Validate (a failed Test goes back to Build) | The fallback |

Fix loops go round at most three times unless you change the limit.

### Building your own

Open **Settings › Workflows**. Templates are read only: `u` makes a global copy and `U` a copy for
the current project.

- **List view:** stages as cards on the left and the selected stage's settings on the right: name,
  type, agent role, whether it starts by itself, optional, instructions, success criteria, retry
  limit, timeout and what happens on failure. `a` adds a stage, `c` copies it, `x` deletes it,
  `Alt+↑` and `Alt+↓` move it.
- **Graph view** (Ctrl+Shift+G, Cmd+Shift+G on a Mac): one box per stage or parallel group. `g`
  runs a box together with the next one, `e` adds an edge (on pass, on fail or on a named result),
  `−` and `+` change a loop's limit, and `a` adds an approval gate after the box.
- **Dry run** (`t`): the path a sample task takes when every stage passes and when the first stage
  that can fail fails once, with anything that would stop the publish.
- **Publish** (Ctrl+Enter, Cmd+Enter on a Mac): edits stay a draft until you publish them as the
  next version. New runs use the newest version; running tasks keep theirs. `X` drops the draft.

Every key is in [Using Tako › Workflows](docs/using-tako.md#workflows).

### How a task picks its workflow

Each workspace of a task resolves its workflow on its own, and the first match wins:

1. The task's own choice (the Inbox setup sheet)
2. The task's source
3. The project's mapping for that workspace
4. The workspace
5. The project
6. The task type's global default
7. Generic

Set levels 3 to 6 in **Settings › Task types**, which shows, for each type, the workflow it uses at
every level. A track snapshots its workflow version when it starts and never follows later edits.

## Task sources

Add sources in **Settings › Sources**; each shows an import preview before you save it.

| Source | Reads | Sign-in |
| --- | --- | --- |
| Manual | `tako task new` and the New task form | none |
| GitHub | A repository's issues | the `gh` CLI, signed in |
| GitLab | A project's issues | the `glab` CLI, signed in |
| Slack | A channel's messages | `TAKO_SLACK_TOKEN` in takod's environment |
| Planio | Issues on a `*.plan.io` site | `TAKO_PLANIO_TOKEN` in takod's environment |

A source can name its own token variable, as long as it starts with `TAKO_` (for example
`TAKO_SLACK_TOKEN_OPS`). Tokens are read from takod's environment, so start takod from a shell
that has them: a Tako opened from the Dock or Start menu may not see your shell's variables.

## Settings you will reach for

Every setting applies at once; takod reads it each time it uses it. Change it in the app or with
`tako config set KEY VALUE [--project P | --workspace W | --agent A]`. `tako config get KEY` shows
the value and the scope it comes from.

| Setting | Default | What it does |
| --- | --- | --- |
| `automation.workflow_engine` | `false` | New tasks go through intake and run on workflows |
| `automation.auto_merge` | `false` | Skip the merge approval |
| `automation.max_active_stages` | `8` | Workflow stages running at once, across all projects |
| `automation.max_parallel_tasks` | `2` | Tasks running at once per project |
| `automation.notify_on` | approval, blocker, clarification, failure | What gets a system notification |
| `verify.command` | `make test` | Verification in the merged checkout, per workspace |
| `delivery.health_command` | empty | Health check after the merge |
| `delivery.deploy_command` | empty | Deploy after the health check |
| `delivery.deploy_env` | empty | Passed to the deploy as `TAKO_DEPLOY_ENV` |
| `delivery.release_tag` | empty | Tag on each merge commit; `{key}` is the task key |

`tako config export` prints your settings, keybindings, themes and templates as TOML, and
`tako config import FILE` applies such a file (`--dry-run` shows the changes first).

## CLI reference

`tako --help` and `tako <command> --help` list every flag; `--json` prints results as JSON.

**For you**

| Command | Does |
| --- | --- |
| `tako project create name=… key_prefix=…` | Create a project (`tako project list` lists them) |
| `tako workspace add --project P --name N --short-code C PATH` | Add a repo to a project |
| `tako agent list` | List agents (and create, update or retire them) |
| `tako task new --project P "goal"` | Create a task |
| `tako config get`, `set`, `export`, `import` | Settings and the config file |
| `tako mode …` | Work mode templates (older pipeline) |
| `tako log KEY` | What a task's agents said and did |
| `tako daemon status`, `restart`, `logs` | The takod daemon |

**For agents** (inside a Tako session, with the session's own token)

| Command | Does |
| --- | --- |
| `tako whoami`, `tako who` | This session, and the team on its task |
| `tako intake submit JSON` | Submit the intake proposal |
| `tako stage done TEXT`, `tako stage fail TEXT` | Finish or fail the running workflow stage |
| `tako send`, `ask`, `inbox`, `reply` | Messages between agents and you |
| `tako claim`, `claims`, `release` | File claims in a shared worktree |
| `tako status`, `note`, `done` | Progress notes |
| `tako task`, `work`, `assign`, `check`, `approval` | Planning, checks and decisions (older pipeline) |

## Known limitations

Tako is pre-release. These are the gaps you are most likely to meet:

- **A Human Approval stage has no approve action yet.** The track stops at the gate. If the stage
  is optional (as in the PR Review template) you pass it with `x` (skip) in the Runs tab; a
  required one can't be passed yet. Until then, use the merge approval as your required human
  gate.
- **A workflow task whose workspace has no agents never starts that track,** and nothing says so.
  Check the agents in the Inbox setup sheet (`e`) before you approve.
- Some saved settings aren't used yet: merge strategy, CI checks, branch pattern, workspace agent
  lists, auto-start and workspace detection.
- There is no CLI for Inbox decisions or approvals yet; use the app.
- Ctrl+N still opens the older New task form, and labels and workspaces can't be edited after
  intake.
- Signed macOS bundles, the system tray and VoiceOver support are still to come.

## Documentation

- [Using Tako](docs/using-tako.md): every screen and its keys, with screenshots
- [CLI walkthrough](docs/cli-walkthrough.md): one task from request to merge with only the CLI
  (older pipeline)
- [State machines](docs/state-machines.md) and [data model](docs/data-model.md)
- [Agent CLI adapters](docs/adapters.md)
- Architecture decisions: [stack](docs/adr/0002-stack.md),
  [workflow engine](docs/adr/0003-workflow-engine.md), [all ADRs](docs/adr/)
- [Performance](docs/perf.md) and [accessibility audit](docs/a11y-audit.md)

## Development

```sh
cargo install --locked cargo-nextest cargo-deny   # once
cargo xtask ci                                    # the full gate: fmt, clippy, tests, e2e, doc tests, deny
cargo nextest run -p tako-core                    # one crate's tests
cargo xtask e2e --list                            # end-to-end scenarios (tests/e2e/)
cargo xtask bench                                 # performance budgets
```

Set `TAKO_HOME` to keep development runs away from your real data. Commits follow Conventional
Commits, and a change is done only when `cargo xtask ci` passes on Linux, Windows and macOS.
[CLAUDE.md](CLAUDE.md) has the crate map and conventions.
