# Tako

**A desktop app that runs a team of AI coding agents on your tasks, and asks you before anything lands.**

You describe the work. Tako works out what kind of task it is and which repos it touches, runs it
through a workflow you control (analyze, build, test, review, validate...), gives every agent its
own terminal and git worktree, and stops at the approval gates you choose. Nothing is merged into
your branches until the gates pass.

Tako drives the agent CLIs you already use (Claude Code, Codex, Gemini CLI, OpenCode and others)
and looks the same on macOS, Windows and Linux.

![Tako's task board, dark theme](docs/screenshots/tasks.png)

## Contents

- [Highlights](#highlights)
- [Install](#install)
- [Core concepts](#core-concepts)
- [The task lifecycle](#the-task-lifecycle)
- [Example: a Shop project from setup to Done](#example-a-shop-project-from-setup-to-done)
  - [1. Create the project](#1-create-the-project)
  - [2. Add the be and fe workspaces](#2-add-the-be-and-fe-workspaces)
  - [3. Set up the agents](#3-set-up-the-agents)
  - [4. Turn on workflows and pick one](#4-turn-on-workflows-and-pick-one)
  - [5. Set up delivery](#5-set-up-delivery)
  - [6. Create a manual task](#6-create-a-manual-task)
  - [7. Review it in the Inbox](#7-review-it-in-the-inbox)
  - [8. Follow the stages](#8-follow-the-stages)
  - [9. Approve the merge](#9-approve-the-merge)
  - [10. Delivery and Done](#10-delivery-and-done)
- [Approval gates](#approval-gates)
- [Workflows in depth](#workflows-in-depth)
- [Task sources](#task-sources)
- [Known limitations](#known-limitations)
- [Documentation](#documentation)

## Highlights

- **A real team, not one chat.** Planner, developer, tester and reviewer agents, each in its own
  live terminal you can watch, type into, split side by side or read as a transcript.
- **Workflows you own.** Eight built-in workflows, a stage builder and a graph view. Every publish
  is a new version, and running tasks keep the version they started on.
- **Many repos per task.** A task can span several workspaces (git repos). Each gets its own
  track through its own workflow, side by side, and delivery merges them together.
- **Tasks from where they already live.** Manual entry, GitHub, GitLab, Slack and Planio. An
  intake agent proposes the type, repos, workflow, agents, priority and acceptance criteria, and
  you review it in the Inbox.
- **You decide what needs you.** An Inbox review before work starts, a merge approval before
  anything lands, and verification, health check and deploy steps after the merge.
- **Keyboard first, mouse friendly.** Every action has a key and a click, a command palette on
  Ctrl+K (Cmd+K on a Mac), and a status bar showing the keys for the current screen.

| | |
|---|---|
| ![Inbox: reviewing intake's proposal](docs/screenshots/inbox.png) | ![Task detail](docs/screenshots/task-detail.png) |
| ![Needs you](docs/screenshots/needs-you.png) | ![Four agent sessions side by side](docs/screenshots/sessions-split.png) |
| ![Dashboard](docs/screenshots/dashboard.png) | ![Settings: Automation](docs/screenshots/settings.png) |

## Install

Tako is built from source for now. You need Rust (the toolchain pinned in `rust-toolchain.toml`;
`rustup` picks it up), at least one agent CLI installed and signed in (for example Claude Code),
and on Linux `libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libfreetype-dev
libfontconfig-dev` (Debian and Ubuntu names) and a Vulkan driver.

```sh
git clone https://github.com/ismail-viva/tako
cd tako
cargo build --release
./target/release/tako-app
```

The app starts Tako's background service (`takod`) for you. It keeps your agents running while
the window is closed.

## Core concepts

| Term | Meaning |
| --- | --- |
| **Project** | A product or effort, with a key prefix (`SHOP`) that names its tasks (`SHOP-12`). |
| **Workspace** | One git repo in a project, with a short code (`be`), a base branch and a verify command. |
| **Agent** | A teammate: a role (planner, developer, tester, reviewer...), an agent CLI, a model, rules and permissions. Agents are shared by all projects; each project picks who it tries first. |
| **Task** | One piece of work, with a **type** (Feature, Bug Fix, Debug, Refactor, Hotfix, Code Review, Documentation, Test, Chore, Research or your own), a **source** and one or more workspaces. |
| **Workflow** | A versioned list of **stages** (Analyze, Plan, Build, Test, Review, Validate, Fix...) with roles, retries, optional stages and what happens on pass or fail. |
| **Track** | A task's path through its workflow in one workspace. A task on be and fe has two tracks that run side by side. |
| **Session** | An agent's terminal for one task, workspace and agent. Its later stages reuse it; a different agent gets a written handoff. |
| **Delivery** | What happens once every track is done: merge approval, merge and verify, health check, deploy, release tag, cleanup. |

## The task lifecycle

Every task sits in one of eight columns on the Tasks board. Workflow stages show on the card (one
chip per workspace) and never become columns of their own.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Inbox: created (manual or a source)
    Inbox --> Ready: you approve
    Inbox --> Backlog: you defer it, or intake has questions
    Backlog --> Ready: you approve
    Ready --> InProgress: the first stage starts
    InProgress --> AwaitingApproval: every track done
    AwaitingApproval --> InProgress: you request changes
    AwaitingApproval --> Done: approved, merged, verified, delivered
    InProgress --> Blocked: a stage fails for good
    AwaitingApproval --> Blocked: delivery fails
    Blocked --> InProgress: you resume or retry
    Inbox --> Archived: rejected or a duplicate
    Done --> Archived
```

| Column | What it means | Who moves it on |
| --- | --- | --- |
| Inbox | New, waiting for your review of intake's proposal | You |
| Backlog | Parked, or intake needs an answer only you have | You |
| Ready | Approved and queued; starts when there is room | Tako |
| In Progress | Stages are running on one or more tracks | Agents and Tako |
| Awaiting Approval | Every track is done; the merge waits for you | You |
| Blocked | A stage or delivery failed and needs a decision | You |
| Done | Merged, verified and delivered | Tako |
| Archived | Rejected, cancelled, a duplicate, or old done work (kept for a week) | |

## Example: a Shop project from setup to Done

This example sets up a **Shop** project with two repos, a Rust API (**be**) and a React web app
(**fe**), and takes one manual task, "Add CSV export to the reports page", through every stage to
Done. Everything happens in the app.

The team: **Atlas** plans, **Nova** builds the backend, **Orion** builds the frontend, **Vega**
tests and **Lyra** reviews.

### 1. Create the project

Open **Projects** (Ctrl+7, Cmd+7 on a Mac) and press `a` (or click **Add project**).

| Field | Value |
| --- | --- |
| Name | Shop |
| Key prefix | SHOP (tasks become SHOP-1, SHOP-2...; it can't change later) |
| Description | Online shop: Rust reports API and React reports page |

Press Enter to save. A banner says the project needs a workspace before its first task.

![Projects](docs/screenshots/projects.png)

### 2. Add the be and fe workspaces

With Shop selected, press `w` (or click **Add workspace**) once for each repo.

| Field | Backend | Frontend |
| --- | --- | --- |
| Path | `~/code/shop-api` (or **Browse…**, Ctrl+O) | `~/code/shop-web` |
| Name | Backend | Frontend |
| Short code | be | fe |
| Branch | main | main |
| Verify | `cargo test` | `npm test` |
| About | Rust API that serves the reports | React page that shows the reports |

- **Verify** must pass in a merged checkout before Tako moves your branch. It runs as a plain
  command, never through a shell.
- **About** is what the planner reads to decide which repos a task touches, so make it specific.
- A folder inside the repo, a `file://` link or a path in quotes all work; Tako finds the repo's
  top.

![Adding a workspace](docs/screenshots/add-workspace.png)

Each workspace shows as a card. Click any field on a card to change it later, including the branch
it merges into, its health check and its deploy command.

### 3. Set up the agents

**Check the agent CLIs.** Open **Settings › Agent CLIs** (Ctrl+, then the section). Claude Code,
Codex, Gemini CLI, OpenCode, omp and pi are built in. Select yours and press `t` to test launch it:
Tako shows its version, or says it isn't on your PATH.

![Settings: Agent CLIs](docs/screenshots/settings-clis.png)

**Add the team.** Open **Agents** (Ctrl+8) and press `n` for each agent:

| Name | Role | CLI | Does |
| --- | --- | --- | --- |
| Atlas | Planner | Claude Code | Intake, analysis and plans |
| Nova | Developer | Claude Code | Builds on be |
| Orion | Developer | Claude Code | Builds on fe |
| Vega | Tester | Claude Code | Tests on both repos |
| Lyra | Reviewer | Claude Code | Reviews on both repos |

An agent's tabs set its model and extra arguments (Model and CLI), the rules it gets at launch
(Rules) and what it may do without asking (Permissions).

![Agents](docs/screenshots/agents.png)

**Pick who Shop tries first.** Back in **Projects**, press `r` to move through the lead and role
rows, then `1` to `9` to add or remove an agent on the selected row: Atlas as planner, Nova and
Orion as developers, Vega as tester, Lyra as reviewer. Agents are tried in the order shown.

### 4. Turn on workflows and pick one

**Turn the workflow engine on.** Open **Settings › Automation**, press `g` until the scope reads
the Shop project, and switch on **Run new tasks on workflows**. Leave **Merge without my
approval** off, so every merge waits for you.

**Pick or make a workflow.** Open **Settings › Workflows**. For a feature, the built-in **Standard
Development** runs:

> Analyze → Plan → Build → Test → Review → Validate, where a failed Test or Review goes back to
> Build (up to three times).

To shape it for Shop, select it and press `U` for a copy in this project. Open the copy and, for
example, select Review and raise its retry limit or set a timeout, or press `a` to add a stage.
Press `t` for a dry run that shows the path a sample task would take, then Ctrl+Enter (Cmd+Enter
on a Mac) to publish it as version 1.

**Map the task type to it.** Open **Settings › Task types**, select **Feature**, and pick your copy
at the Shop level. You can also give be or fe a workflow of its own at the workspace level.

### 5. Set up delivery

Open **Settings › Delivery** (press `g` for the Shop scope):

| Row | Example | Effect |
| --- | --- | --- |
| Health check | `./scripts/smoke` | Runs in each repo after the merge; a failure blocks the task |
| Deploy command | `./scripts/deploy` | Runs in each repo after the health check |
| Deploy environment | staging | Given to the deploy command as `TAKO_DEPLOY_ENV` |
| Release tag | `release-{key}` | Tag on each merge commit; `{key}` is the task key |

Leave a row empty to skip that step.

### 6. Create a manual task

Press **Ctrl+N** (Cmd+N on a Mac) anywhere.

| Field | Value |
| --- | --- |
| Goal | Add CSV export to the reports page: an endpoint that streams the report as CSV, and an Export button that downloads it |
| Workspaces | be and fe (Space toggles a chip), or leave "Let the planner choose" |
| Priority | P1 |

Press Ctrl+Enter to create **SHOP-1**. Manual tasks never approve themselves, so SHOP-1 waits for
your review.

![New task](docs/screenshots/new-task-light.png)

### 7. Review it in the Inbox

Atlas runs **intake** on SHOP-1 and proposes its setup: type **Feature**, workspaces be and fe
with a reason for each, the workflow and agents per workspace, acceptance criteria, priority and
any open questions. If Atlas has questions or low confidence, the task goes to **Backlog** marked
*Needs info*; otherwise it lands in the **Inbox** (under Tasks in the sidebar) marked *Ready to
review*.

![Inbox: reviewing intake's proposal](docs/screenshots/inbox.png)

Every value carries a chip: **AI** (hover for Atlas's reason), **Inherited** (and from which
level) or **Override** (your change). Press `e` to adjust the setup:

- Check that **be** has Nova (developer), Vega (tester) and Lyra (reviewer), and **fe** has Orion,
  Vega and Lyra. A workspace with no agents never starts.
- Change the workflow for this task only, if you want. It never changes the shared workflow.

Move with `j` `k`, change a value with `←` `→`, and press `Backspace` on an Override to reset it.
Then decide:

| Key | Does |
| --- | --- |
| `a` | Approve: SHOP-1 moves to **Ready** (this also answers Atlas's open questions) |
| `b` | Send it to Backlog |
| `x` | Reject it (asks first) |
| `d` | Archive it as a duplicate (asks first) |

Press `a`.

### 8. Follow the stages

Tako opens a run with two tracks, be and fe, and starts their first stages. SHOP-1 moves to **In
Progress**. On the board its card shows one chip per workspace with that workspace's stage and a
progress line.

A typical run of the Standard workflow:

| Stage | be | fe |
| --- | --- | --- |
| Analyze, Plan | Atlas | Atlas |
| Build | Nova writes the endpoint | Orion adds the Export button |
| Test | Vega finds the empty report has no header row: **fail**, back to Build | Vega passes it |
| Build, again | Nova fixes the header | |
| Test, again | Vega passes it | |
| Review | Lyra approves | Lyra approves |
| Validate | Waits until both tracks get here, then checks the change as a whole | |

Each agent works in its own session, reused for its later stages, and gets the earlier stages'
outputs plus a handoff note when the work changes hands.

**Watch it:**

- **Task detail › Runs** (Enter on SHOP-1, then `2`): one lane per workspace with each stage's
  agent, times, inputs, outputs, attempts and handoff. Here you see be's failed Test and its
  second Build.
- **Sessions** (Ctrl+4): every agent's live terminal, side by side. Press `i` to type into one
  (Ctrl+Space stops), `w` to read it as a transcript.
- **Needs you** (Ctrl+2): questions and permission prompts from the agents as they come. Answer
  with `a`, `x`, `1` or `2`, or write a reply with `n`.

**Steer it** from the Runs tab: `r` retries a stage, `Shift+R` gives it to another agent, `x`
skips an optional stage and `u` resumes a blocked track. Tako asks first when that would stop work
in progress.

![Sessions side by side](docs/screenshots/sessions-split.png)

### 9. Approve the merge

When both tracks pass Validate, SHOP-1 moves to **Awaiting Approval** and a merge approval appears
in **Needs you**, counted on the sidebar badge. The task's **Delivery** tab (`3`) lists each
workspace's branch, checks and merge.

| Key in Needs you | Does |
| --- | --- |
| `a` | Approve: delivery goes on |
| `n`, then `c` | Write feedback, then request changes: a new run starts and SHOP-1 goes back to In Progress |
| `x` | Reject: SHOP-1 is archived |

Press `a`.

### 10. Delivery and Done

Tako merges the task branch of be and of fe, each in a short-lived checkout, and runs each repo's
verify command (`cargo test`, `npm test`) there. Only when **both** merged and verified do the
main branches move. Then it runs the health check, the deploy and the release tag, cleans up the
task's worktrees and branches, and moves SHOP-1 to **Done**.

![Approved and delivered](docs/screenshots/needs-approved.png)

If anything fails (a merge conflict, a failing test, the health check), SHOP-1 moves to
**Blocked**, both main branches stay as they were, and a failure item in Needs you says what went
wrong.

## Approval gates

| Gate | Where you decide | Manual or automated | Where to set it |
| --- | --- | --- | --- |
| Intake review | Inbox: approve, backlog, reject, duplicate | Manual for manual tasks; automated for a source set to auto approve | The source, in Settings › Sources |
| Intake questions | Inbox or Backlog: edit the setup, then approve | Manual | Intake's confidence and questions |
| Agent permission prompts | Needs you: allow or deny | Manual | The agent's Permissions tab |
| Human Approval stage | Runs tab | Manual (see [limitations](#known-limitations)) | The workflow |
| Merge approval | Needs you: approve, request changes, reject | Manual by default; automated with **Merge without my approval** | Settings › Automation |
| Verification | none | Automated, blocks on failure | The workspace's Verify field |
| Health check, deploy, release tag | none | Automated when set, blocks on failure | Settings › Delivery, or the workspace card |

For a hands-off flow: a source set to auto approve, a workflow without Human Approval stages, and
**Merge without my approval** on. For full supervision: manual tasks with that switch off.

## Workflows in depth

### Built-in workflows

| Workflow | Stages | Default for |
| --- | --- | --- |
| Standard Development | Analyze → Plan → Build → Test → Review → Validate | Feature |
| TDD | Analyze → Generate Tests → Build → Test → Fix (optional) → Review | Test |
| Bug Fix | Analyze Bug → Reproduce → Generate Regression Test → Fix → Test → Review (optional) | Bug Fix |
| Debug | Analyze → Reproduce → Investigate → Fix → Validate | Debug |
| Refactoring | Analyze → Plan → Build → Test → Review | Refactor |
| PR Review | Analyze Changes → Review Code → Run Checks (optional) → Generate Feedback → Human Approval (optional) | Code Review |
| Quick Task | Analyze → Build → Test (optional) → Validate | Hotfix, Documentation, Chore, Research |
| Generic | Analyze → Build → Test → Validate | Anything else |

### The builder

In **Settings › Workflows**, templates are read only: `u` makes a global copy and `U` a copy for
the current project.

- **List view:** stages as cards, and the selected stage's settings: name, type, agent role,
  whether it starts by itself, optional, instructions, success criteria, retry limit, timeout and
  what happens on failure. `a` adds a stage, `c` copies, `x` deletes, `Alt+↑` `Alt+↓` move it.
- **Graph view** (Ctrl+Shift+G, Cmd+Shift+G on a Mac): one box per stage or group of stages that
  run together. `g` runs a box together with the next, `e` adds a branch (on pass, on fail or on a
  named result), `−` `+` change a loop's limit, and `a` adds an approval gate after the box.
- **Dry run** (`t`): the path a sample task takes when every stage passes, and when the first
  stage that can fail fails once.
- **Publish** (Ctrl+Enter): edits stay a draft until you publish them as the next version. New
  runs use the newest version; running tasks keep theirs.

Every key is in [Using Tako › Workflows](docs/using-tako.md#workflows).

### How a task picks its workflow

Each workspace of a task picks its workflow on its own; the first match wins:

1. The task's own choice (the Inbox setup sheet)
2. The task's source
3. The project's choice for that workspace
4. The workspace
5. The project
6. The task type's default
7. Generic

**Settings › Task types** shows, for each type, the workflow it uses at every level.

## Task sources

Besides manual tasks, Tako can import work. Add sources in **Settings › Sources**; press `p` to
preview what a source would import.

| Source | Imports | Sign-in |
| --- | --- | --- |
| Manual | Tasks you create (Ctrl+N) | none |
| GitHub | A repository's issues | the GitHub CLI (`gh`), installed and signed in |
| GitLab | A project's issues | the GitLab CLI (`glab`), installed and signed in |
| Slack | A channel's messages | a token in `TAKO_SLACK_TOKEN` |
| Planio | Issues on a `*.plan.io` site | a token in `TAKO_PLANIO_TOKEN` |

Tokens are read from the environment Tako's service starts in. A Tako opened from the Dock or
Start menu may not see your shell's variables, so set them where your system starts apps, or start
Tako from a terminal that has them.

## Known limitations

Tako is pre-release. These are the gaps you are most likely to meet:

- **A Human Approval stage can't be approved yet.** The track stops there. An optional one (as in
  PR Review) can be skipped with `x` in the Runs tab; a required one can't be passed. Use the
  merge approval as your required human gate for now.
- **A workspace with no agents never starts its track,** and nothing says so. Check the agents in
  the Inbox setup sheet (`e`) before you approve.
- Some saved settings aren't used yet: merge strategy, CI checks, task branch name, workspace
  agent lists, auto-start and workspace detection.
- The New task form is still the older one, and labels and workspaces can't be changed after
  intake.
- Signed macOS bundles, the system tray and VoiceOver support are still to come.

## Documentation

- [Using Tako](docs/using-tako.md): every screen and its keys, with screenshots
- [The tako CLI](docs/cli.md): set up and script Tako from a terminal, settings keys, and the
  commands agents use
- [State machines](docs/state-machines.md) and [data model](docs/data-model.md)
- [Agent CLI adapters](docs/adapters.md)
- Architecture decisions: [stack](docs/adr/0002-stack.md),
  [workflow engine](docs/adr/0003-workflow-engine.md)
- [Performance](docs/perf.md) and [accessibility audit](docs/a11y-audit.md)
- Contributing: [CLAUDE.md](CLAUDE.md) has the crate map, conventions and the `cargo xtask ci`
  gate
