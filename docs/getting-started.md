# Getting started

This guide sets up Tako in the app, with no commands, and takes one manual task from request to Done. For the screens and every key, see [Using Tako](using-tako.md).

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
| **Profile** | Economy, Balanced or Performance: how thorough a task's workflow is, and which model its agents use. |
| **Delivery** | What happens once every track is done: merge approval, merge and verify, health check, deploy, release tag, cleanup. |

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

![Projects](screenshots/projects.png)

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
- **About** is what the Writer reads to decide which repos a task touches, so make it specific.
- A folder inside the repo, a `file://` link or a path in quotes all work; Tako finds the repo's
  top.

![Adding a workspace](screenshots/add-workspace.png)

Each workspace shows as a card. Click any field on a card to change it later, including the branch
it merges into, its health check and its deploy command.

### 3. Set up the agents

**Check the agent CLIs.** Open **Settings › Agent CLIs** (Ctrl+, then the section). Claude Code,
Codex, Gemini CLI, OpenCode, omp and pi are built in. Select yours and press `t` to test launch it:
Tako shows its version, or says it isn't on your PATH.

![Settings: Agent CLIs](screenshots/settings-clis.png)

**Meet the team.** Tako comes with a Lead, a Writer, an Analyst, a Developer, a Tester and a
Reviewer, which is enough to run a task. To add your own, open **Agents** (Ctrl+8) and press `n`
for each one; yours go first:

| Name | Role | CLI | Does |
| --- | --- | --- | --- |
| Atlas | Planner | Claude Code | Leads: analysis and plans |
| Nova | Developer | Claude Code | Builds on be |
| Orion | Developer | Claude Code | Builds on fe |
| Vega | Tester | Claude Code | Tests on both repos |
| Lyra | Reviewer | Claude Code | Reviews on both repos |

An agent's tabs set its model and extra arguments (Model and CLI), the rules it gets at launch
(Rules) and whether it may message you on its own (Permissions).

![Agents](screenshots/agents.png)

**Pick who Shop tries first.** Back in **Projects**, press `r` to move through the lead and role
rows, then `1` to `9` to add or remove an agent on the selected row: Atlas as lead, Nova and
Orion as developers, Vega as tester, Lyra as reviewer. Agents are tried in the order shown.

### 4. Pick a workflow

Every task runs on a workflow. In **Settings › Automation**, leave **Merge without my approval**
off, so every merge waits for you.

**Pick or make a workflow.** Open **Settings › Workflows**. For a feature, the built-in **Standard
Development** runs, on the Balanced profile:

> Analyze and Plan (the Lead, in one session) → Build → Test → Review → Validate, where a failed
> Test, Review or Validate goes back to Build (up to two times each).

Economy is shorter and Performance checks more; the tabs above the graph show each.

To shape it for Shop, select it and press `U` for a copy in this project. Open the copy and, for
example, select Review and set a timeout, or press `a` to add a stage after it. Press `t` for a dry
run that shows the path a sample task would take, then Ctrl+Enter (Cmd+Enter on a Mac) to publish it.

**Map the task type to it.** Open **Settings › Task types**, select **Feature**, and pick your copy
at the Shop level. You can also give be or fe a workflow of its own at the workspace level.

### 5. Set up delivery

In **Projects**, press `t` until **Delivery** shows:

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
| Task | Add CSV export to the reports page: an endpoint that streams the report as CSV, and an Export button that downloads it |
| Workspaces | be and fe (Space toggles a chip), or leave "Let the Writer choose" |
| Profile | Leave it on the project's, or pick Economy, Balanced or Performance for this task |
| How to write it | Rewrite, or Goal to be asked about it first |
| Priority | P1 |

Press Ctrl+Enter to create **SHOP-1**. Manual tasks never approve themselves, so SHOP-1 waits for
your review.

![New task](screenshots/new-task-light.png)

### 7. Review it in the Inbox

The **Writer** turns SHOP-1 into a complete task: title, description, goals, acceptance criteria and
definition of done, plus its type (**Feature**), priority, workspaces be and fe with a reason for
each, and their workflow and agents. If it has open questions or low confidence, the task goes to **Backlog** marked
*Needs info*; otherwise it lands in the **Inbox** (under Tasks in the sidebar) marked *Ready to
review*.

![Inbox: reviewing a written task](screenshots/inbox.png)

Every value carries a chip: **AI** (hover for the Writer's reason), **Inherited** (and from which
level) or **Override** (your change). Press `e` to adjust the setup:

- Check that **be** has Nova (developer), Vega (tester) and Lyra (reviewer), and **fe** has Orion,
  Vega and Lyra. A role you leave empty gets the project's default agent.
- Change the workflow for this task only, if you want. It never changes the shared workflow.

Move with `j` `k`, change a value with `←` `→`, and press `Backspace` on an Override to reset it.
Then decide:

| Key | Does |
| --- | --- |
| `a` | Approve: SHOP-1 moves to **Ready** (this also answers its open questions) |
| `Shift+W` | Rewrite: tell the Writer what to change |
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

Each agent works in its own session, reused for its later stages. When the work changes hands, the
next agent gets the goal, the criteria and what the stage before passed on.

**Watch it:**

- **Task detail › Run** (Enter on SHOP-1, then `2`): the workflow as a graph, one lane per
  workspace. Click a stage for its agent, times, changed files, checks, output and handoff. Here you see be's failed Test and its
  second Build.
- **Sessions** (Ctrl+4): every agent's live terminal, side by side. Press `i` for Insert mode, where
  every key goes to the agent (Ctrl+Space goes back), and `w` to read the same panes as pages, where
  `f` picks what shows. `a` on the task opens its running agents here.
- **Needs you** (Ctrl+2): questions and permission prompts from the agents as they come. Answer
  with `a`, `x`, `1` or `2`, or write a reply with `n`.

**Steer it** from the Run tab: `r` retries a stage, `Shift+R` gives it to another agent, `x`
skips an optional stage, `u` resumes a blocked track, and on a Human Approval stage `a` approves
and `Shift+X` rejects (it also waits in Needs you). Tako asks first when that would stop work
in progress.

![Sessions side by side](screenshots/sessions-split.png)

### 9. Approve the merge

When both tracks pass Validate, SHOP-1 moves to **Awaiting Approval** and a merge approval appears
in **Needs you**, counted on the sidebar badge. The task's **Delivery** tab (`3`) shows each
workspace's checks and merge as a graph.

| Key in Needs you | Does |
| --- | --- |
| `a` | Approve: delivery goes on |
| `n`, then `c` | Write feedback, then request changes: a new run starts and SHOP-1 goes back to In Progress |
| `x` | Reject: Tako asks first, then SHOP-1 is archived |

Press `a`.

### 10. Delivery and Done

Tako merges the task branch of be and of fe, each in a short-lived checkout, and runs each repo's
verify command (`cargo test`, `npm test`) there. Only when **both** merged and verified do the
main branches move. Then it runs the health check, the deploy and the release tag, cleans up the
task's worktrees and branches, and moves SHOP-1 to **Done**.

![Approved and delivered](screenshots/needs-approved.png)

If anything fails (a merge conflict, a failing test, the health check), SHOP-1 moves to
**Blocked**, both main branches stay as they were, and the Delivery tab says what went wrong.
