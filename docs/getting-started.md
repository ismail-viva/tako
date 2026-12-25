# Getting started

This guide goes from an open Tako to a merged task, with no commands. For the screens and every key,
see [Using Tako](using-tako.md). To install Tako, see the [README](../README.md#install). You also
need Git and one agent CLI, such as Claude Code, installed and signed in.

The pictures show made-up sample work.

## Your first task

### 1. Open your project folder

![The first run](screenshots/first-run.png)

Start Tako and press `o` to choose the folder, or `p` to type its path. It must be the top of a git
repo. There is no form: Tako looks at the repo and sets the rest up.

### 2. Check what Tako picked

![The project is ready](screenshots/ready.png)

| Row | What Tako picked |
| --- | --- |
| Project | A name from the folder, and a key that names its tasks (`SA-1`) |
| Branch | The repo's default branch. Tasks start from it and merge into it |
| Check command | What must pass before a merge, like `cargo test` or `npm test` |
| Agent CLI | The one it found on your PATH |
| Team | The built-in agents |
| Asks you | When Tako asks you: before each merge |

**Change** beside a row opens the place to change it, now or later. The key can change until the first
task. If Tako found no check command, it asks you for one before the first merge.

The check command runs the task's own code on your computer, before you approve the merge.

### 3. Say what you want

Type the task in the box, in your own words, and press **Ctrl+Enter** (Cmd+Enter on a Mac):

> Add CSV export to the orders page: a button that downloads the month as a file.

Later, **Ctrl+N** opens the same box from anywhere.

![New task](screenshots/new-task-light.png)

The Writer turns it into a full task with a goal and acceptance criteria. Then agents start by
themselves. If the Writer has a question, it waits for your answer in **Needs you** first. To be asked
about the goal before it is written, turn on **Ask me first** under the text.

### 4. Watch it, or do something else

![Dashboard](screenshots/dashboard.png)

The **Dashboard** shows each running task, its stage and what its agent does. Press `w` there to read
along, or open the task with Enter and press `2` for its **Progress**:

![A task's Progress](screenshots/task-detail.png)

You can close the window. The agents keep working, and Tako tells you when it needs you or a task is
done.

### 5. Answer in Needs you

**Needs you** (Ctrl+2) has everything that waits for you: questions, permission prompts, problems and
merges.

![Needs you](screenshots/needs-you.png)

When the work is done, Tako tries the merge on a copy, runs the check command, and asks you. The card
says whether it merges cleanly, how the check went, how many criteria are met and which files change.

| Key | Does |
| --- | --- |
| `d` | Read the changes |
| `a` | Merge |
| `c` | Ask for changes: write what, and the developer starts again |
| `x` | Reject: nothing is merged and the task is archived (asks first) |

If a merge clashes or the check fails, Tako sends the work back to the developer up to twice before it
asks you what to do.

Press `a`. Your branch moves, the task's worktree goes away, and the task is **Done**.

## Core concepts

| Term | Meaning |
| --- | --- |
| **Project** | A product or effort, with a key prefix (`SHOP`) that names its tasks (`SHOP-12`). |
| **Workspace** | One git repo in a project, with a short code (`bac`), a base branch and a check command. |
| **Agent** | A teammate: a role (planner, developer, tester, reviewer...), an agent CLI, a model, rules and permissions. Agents are shared by all projects; each project picks who it tries first. |
| **Task** | One piece of work, with a **type** (Feature, Bug Fix, Debug, Refactor, Hotfix, Code Review, Documentation, Test, Chore, Research or your own), a **source** and one or more workspaces. |
| **Workflow** | A versioned list of **stages** (Analyze, Plan, Build, Test, Review, Validate, Fix...) with roles, retries, optional stages and what happens on pass or fail. |
| **Track** | A task's path through its workflow in one workspace. A task on bac and fro has two tracks that run side by side. |
| **Session** | An agent's terminal for one task, workspace and agent. Its later stages reuse it; a different agent gets a written handoff. |
| **Profile** | Economy, Balanced or Performance: how thorough a task's workflow is, and which model its agents use. |
| **Delivery** | What happens once every track is done: a trial merge and check, your approval, the merge, health check, deploy, release tag, cleanup. |
| **Autonomy** | When Tako asks you: only when stuck, before merge (the default) or at every step. |

## Example: a Shop project with two repos

This example sets up a **Shop** project with two repos, a Rust API (**bac**) and a React web app
(**fro**), and its own team, and takes one task, "Add CSV export to the reports page", through every
stage to Done. Everything happens in the app.

The team: **Atlas** plans, **Nova** builds the backend, **Orion** builds the frontend, **Vega**
tests and **Lyra** reviews.

### 1. Open the first repo and add the second

Press `Space O` (or `n` on **Projects**) and open `~/code/backend`. Then open **Projects** (Ctrl+7,
Cmd+7 on a Mac), press `e` and change the name to Shop and the key prefix to SHOP. Tasks become
SHOP-1, SHOP-2 and so on, and the prefix stays once the first task has it.

![Projects](screenshots/projects.png)

Press `w` (or click **Add workspace**) and add the frontend. On the backend's card, click the About
field and fill it in too. A workspace's name, short code and path stay as they were when it was added.

| Field | Backend | Frontend |
| --- | --- | --- |
| Path | `~/code/backend` | `~/code/frontend` (or **Browse…**, Ctrl+O) |
| Name | Backend | Frontend |
| Short code | bac, from its name | fro, or type your own |
| Branch | main | main |
| Verify | `cargo test` | `npm test` |
| About | Rust API that serves the reports | React page that shows the reports |

- **Verify** is the check command. It must pass in a merged checkout before Tako asks you about the
  merge. It runs as a plain command, never through a shell. Leave it empty and Tako finds it.
- **About** is what the Writer reads to decide which repos a task touches, so make it specific.
- A folder inside the repo, a `file://` link or a path in quotes all work here; Tako finds the repo's
  top.

![Adding a workspace](screenshots/add-workspace.png)

### 2. Set up the agents

**Check the agent CLIs.** Open **Settings › Agent CLIs** (Ctrl+, then `C`). Claude Code,
Codex, Gemini CLI, OpenCode, omp and pi are built in. Select yours and press `t` to test launch it:
Tako shows its version, or says it isn't on your PATH.

![Settings: Agent CLIs](screenshots/settings-clis.png)

**Meet the team.** Tako comes with a Lead, a Writer, an Analyst, a Developer, a Tester and a
Reviewer, which is enough to run a task. To add your own, open **Agents** (Ctrl+8) and press `n`
for each one; yours go first:

| Name | Role | CLI | Does |
| --- | --- | --- | --- |
| Atlas | Planner | Claude Code | Leads: analysis and plans |
| Nova | Developer | Claude Code | Builds on bac |
| Orion | Developer | Claude Code | Builds on fro |
| Vega | Tester | Claude Code | Tests on both repos |
| Lyra | Reviewer | Claude Code | Reviews on both repos |

An agent's sections set its model and extra arguments (Model and CLI), the rules it gets at launch
(Rules) and whether it may message you on its own (Permissions).

![Agents](screenshots/agents.png)

**Pick who Shop tries first.** Back in **Projects**, press `r` to move through the lead and role
rows, then `1` to `9` to add or remove an agent on the selected row: Atlas as lead, Nova and
Orion as developers, Vega as tester, Lyra as reviewer. Agents are tried in the order shown.

### 3. Pick a workflow

Every task runs on a workflow. Open **Settings › Workflows**. For a feature, the built-in **Standard
Development** runs, on the Balanced profile:

> Analyze and Plan (the Lead, in one session) → Build → Test → Review → Validate, where a failed
> Test, Review or Validate goes back to Build (up to two times each).

Economy is shorter and Performance checks more; the tabs above the graph show each.

To shape it for Shop, select it and press `D` for a copy in this project. Open the copy and, for
example, select Review and set a timeout, or press `n` to add a stage after it. Press `t` for a dry
run that shows the path a sample task would take, then Ctrl+Enter (Cmd+Enter on a Mac) to publish it.

**Map the task type to it.** Open **Settings › Task types**, select **Feature**, and pick your copy
at the Shop level. You can also give bac or fro a workflow of its own at the workspace level.

**Choose when Tako asks you.** **Settings › Automation** has three levels: Only when stuck, Before
merge (the default) and At every step. `g` switches between every project and this one.

![Settings: Automation](screenshots/settings-automation.png)

### 4. Set up delivery

In **Projects**, press `t` until **Delivery** shows:

| Row | Example | Effect |
| --- | --- | --- |
| Health check | `./scripts/smoke` | Runs in each repo after the merge; a failure blocks the task |
| Deploy command | `./scripts/deploy` | Runs in each repo after the health check |
| Deploy environment | staging | Given to the deploy command as `TAKO_DEPLOY_ENV` |
| Release tag | `release-{key}` | Tag on each merge commit; `{key}` is the task key |

Leave a row empty to skip that step.

### 5. Create the task

Press **Ctrl+N** (Cmd+N on a Mac) anywhere and type:

> Add CSV export to the reports page: an endpoint that streams the report as CSV, and an Export button
> that downloads it

The chips are optional. Under **More** you can pick the workspaces bac and fro, a priority, a profile and
the tasks it waits for. What you leave, the Writer picks. Press Ctrl+Enter to start **SHOP-1**.

The **Writer** turns SHOP-1 into a complete task: title, description, goals, acceptance criteria and
definition of done, plus its type (**Feature**), priority, workspaces bac and fro with a reason for
each, and their workflow and agents. It then starts by itself when there is room.

It waits for you in **Needs you** as a *Task to review* only when the Writer has a question, when the
task came from GitHub, GitLab, Slack or Planio, or when Tako asks you at every step:

| Key | Does |
| --- | --- |
| `a` | Start it |
| `e` | Change its type, priority, workflow or agents |
| `c` | Ask for changes, with a note to the Writer |
| `Shift+W` | Have the Writer rewrite it |
| `b` | Send it to the backlog |
| `x` | Reject it (asks first) |
| `Shift+D` | Close it as a duplicate (asks first) |

### 6. Follow the stages

Tako opens a run with two tracks, bac and fro, and starts their first stages. SHOP-1 moves to
**Running**. Its card on the board shows a strip of stages for each workspace and who is at it.

A typical run of the Standard workflow:

| Stage | bac | fro |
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

- **The task's Progress** (Enter on SHOP-1, then `2`): the stages of each workspace, then the
  delivery. Select a step for what happens in it, its agent, times, changed files, checks and handoff.
  Here you see bac's failed Test and its second Build. `v` shows it all as one graph.
- **Its Changes** (`3`): every commit on the task's branches, with its lines.
- **Sessions** (Ctrl+4): every agent's live terminal, side by side. Press `i` for Insert mode, where
  every key goes to the agent (Ctrl+Space goes back), and `w` to read the same panes as pages, where
  `f` picks what shows. `t` on the task opens its running agents here.
- **Needs you** (Ctrl+2): questions and permission prompts from the agents as they come.

**Steer it** on Progress: `r` retries a stage, `Shift+R` gives it to another agent, `>` skips an
optional stage and `u` resumes a blocked track. `Shift+X` cancels the task. Tako asks first when that
would stop work in progress.

![Sessions side by side](screenshots/sessions-split.png)

### 7. Approve the merge

When both tracks pass Validate, Tako merges the task branch of bac and of fro on copies and runs each
repo's check command there (`cargo test`, `npm test`). Then the merge waits in **Needs you**, with
what came of it for each repo. Press `a` to merge, or `c` to say what should change.

### 8. Delivery and Done

The main branches move only when **both** repos merged and passed. Then Tako runs the health check, the
deploy and the release tag, cleans up the task's worktrees and branches, and SHOP-1 is **Done**. Tako
sends you a notification when its window isn't in front.

If a step fails (a clash that comes back after two tries, a failing health check), SHOP-1 shows as a
**Problem** in Needs you, with what went wrong. Try again (`a`), send it back with a note (`c`), give it
to another agent (`g`) or cancel it (`x`).
