# Tako

**Your own team of AI coding agents, in one desktop app. You say what you want. They build it. You approve it.**

[![CI](https://github.com/ismail-viva/tako/actions/workflows/ci.yml/badge.svg)](https://github.com/ismail-viva/tako/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/rust-1.100-orange)
![macOS | Windows | Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-blue)

![The Tako dashboard: what runs, what needs you and what is done](docs/screenshots/dashboard.png)

## What is Tako?

AI coding tools such as Claude Code, Codex and Gemini CLI can write code for you. Tako puts them to
work as a team.

Tasks come in from the places you already use, such as GitHub, GitLab, Slack or Planio, or you write
them yourself. Each task goes through a workflow: one agent plans it, one writes the code, one tests
it and one reviews it. Then a delivery pipeline merges the work, checks it and can deploy it.

You decide where Tako stops and asks you, and what it does by itself.

Think of it like a small software team: the agents do the work, and you are the boss.

## Why use Tako?

Using one AI tool in one terminal is easy. Using it for real work, all day, gets hard:

| Without Tako | With Tako |
| --- | --- |
| You tell the AI every next step: plan, build, test, fix | The steps run one after another by themselves |
| You keep many terminal windows open and lose track | One screen shows every task and every agent |
| The AI that wrote the code also says the code is good | A separate tester and reviewer check it |
| Two agents change the same files and break each other's work | Each task gets its own separate copy of the code |
| You keep checking if the AI is waiting for you | Every question waits for you in one list, **Needs you**, and Tako notifies you |
| You copy issues from GitHub or Slack into the AI by hand | Tako brings them in as tasks |
| Many tasks are started, but none gets finished | A limit on running tasks, and urgent tasks go first |
| You are not sure what was changed, or when | Nothing is merged until you approve it |

## How it works

Every task goes through three parts: **source → workflow → delivery**.

```mermaid
flowchart TD
    S["<b>1. Sources</b><br/>Written by you, or from<br/>GitHub, GitLab, Slack, Planio"]
    S --> AI["AI writes the task and picks its<br/>type, workflow and priority"]
    AI --> W["<b>2. Workflow</b><br/>Agents plan, build,<br/>test and review"]
    W --> T["Tako tries the merge on a copy<br/>and runs your check"]
    T -->|It clashes or fails| W
    T --> B{"You approve<br/>the merge"}
    B -->|Ask for changes| W
    B --> D["<b>3. Delivery</b><br/>Merge, health check,<br/>deploy, release tag"]
    D --> E["Done"]
```

### 1. Tasks come from many sources

| Source | What becomes a task |
| --- | --- |
| **GitHub** | Issues, and pull requests if you turn them on |
| **GitLab** | Issues |
| **Slack** | Messages in a channel |
| **Planio** | Issues |
| **Manual** | Anything you write in Tako. One line is enough |

Tako checks your sources every few minutes. You can use labels to bring in only some items. When a
task is done, Tako also reports back: it comments on the GitHub or GitLab issue and closes it, adds
a note in Planio, or replies in Slack.

### 2. AI prepares the task and picks the workflow

The Writer agent reads the task and your code. It adds a clear goal and a checklist for "done", and
then it chooses:

- the **task type**, such as Feature, Bug Fix, Refactor or Documentation
- the **workflow** that fits the work. Each task type has its own default
- the **priority**, from urgent to low
- the **parts of your project** that need to change, and the agents for the job

You can change any of these before the work starts. What you set yourself is kept.

### 3. Agents follow the workflow

A workflow is the list of steps a task goes through. Tako has eight ready to use, for example:

| Workflow | Steps |
| --- | --- |
| **Standard Development** | Analyze → Plan → Build → Test → Review → Validate |
| **Bug Fix** | Analyze Bug → Reproduce → Regression Test → Fix → Test → Review |
| **Quick Task** | Analyze → Build → Validate |

Each comes in three sizes, which a task's **profile** picks: **Economy** for small work, **Balanced**
for most, and **Performance** for hard or risky work, with a model of your choice for each.

Copy one and change it in the graph editor, or build your own: add, remove or move steps, choose who
does each step, what the next one is told, and what happens when a step fails. See [Workflows](docs/workflows.md).

### 4. The delivery pipeline finishes the job

Each project has its own delivery pipeline:

1. **Try the merge:** Tako merges the work on a copy and runs your check command, such as your tests.
   If that fails, the work goes back to the developer
2. **Merge:** once you approve, your branch moves
3. **Health check:** make sure the merged version works
4. **Deploy:** run your deploy command
5. **Release tag:** mark the version in git

The merge always happens. The last three are up to you: leave one empty and Tako skips it. If a
step fails, Tako stops and tells you why.

## You are in control

You choose when Tako asks you, for everything, for one project or for one task:

| Level | Before work starts | The plan | The merge |
| --- | --- | --- | --- |
| **Only when stuck** | Starts by itself | Goes on | Merges once your checks pass |
| **Before merge** (the default) | Starts by itself | Goes on | Asks you |
| **At every step** | Asks you | Asks you | Asks you |

Three things always reach you: questions, permission prompts and problems. Tasks that come from outside,
such as GitHub issues, wait for your OK before they start, unless you trust the source. You can also
add a Human Approval step anywhere in a workflow.

You say yes, ask for changes or say no. So one project can check with you at every step, while
another goes from issue to deploy by itself and asks you only when an agent is stuck.

## Urgent work first

When everything starts at once, nothing gets finished. Tako prevents this in two ways:

- **Priority.** Every task has one, from urgent to low. When there is room, the most important task
  starts next. You can also change the order yourself.
- **A limit on running tasks.** Each project runs only a few tasks at the same time: two, until you
  change it. The next task waits until a running one is finished.

So urgent tasks go first, less important ones wait their turn, and started work gets finished.

## What you get

- **A ready team.** Lead, Writer, Analyst, Developer, Tester and Reviewer come with Tako. You can
  change them or add your own.
- **The AI tools you already use.** Tako works with Claude Code, Codex, Gemini CLI, OpenCode, omp
  and pi. Different agents can use different tools.
- **You can see everything.** Watch each agent work live, type to it, or read what it did later.
- **One task, many repos.** A task can change your backend and your frontend together. Both are
  merged only when both are ready.
- **No setup form.** Open a folder. Tako finds your branch, your tests and your AI tool.
- **All settings in the app.** Sources, task types, workflows, agents, approvals, limits and delivery
  are all set up in Tako's own screens. Only the sign-ins for your sources live outside it.
- **Work goes on in the background.** Close the Tako window and the agents keep working.
- **Clear usage numbers.** See the tokens, time and estimated cost of your agents.
- **Keyboard or mouse.** Use whichever you like.

| | |
|---|---|
| ![Needs you](docs/screenshots/needs-you.png) | ![A task's Progress](docs/screenshots/task-detail.png) |
| **Needs you:** every question, problem and merge in one list | **A task's progress:** who does what, step by step |
| ![Task board](docs/screenshots/tasks.png) | ![Agent sessions side by side](docs/screenshots/sessions-split.png) |
| **Tasks:** see where every task is, and why | **Sessions:** watch your agents work, side by side |

The pictures show made-up sample work.

## Who is it for?

- **Developers** who want to hand over whole tasks, not only single questions.
- **Team leads and founders** who have more ideas than time.
- **Anyone with a code project** who can say clearly what they want. You need a little help from a
  terminal to install Tako. After that, you work in the app.

## Install

Tako is new and still changing. Installers for Linux, macOS and Windows are on the
[Releases](https://github.com/ismail-viva/tako/releases) page, and the
[changelog](CHANGELOG.md) says which file is yours. You also need [Git](https://git-scm.com) and at
least one AI coding tool, such as Claude Code, installed and signed in.

### Build it yourself

**You need:**

- [Git](https://git-scm.com)
- [Rust](https://rustup.rs), the language Tako is written in
- At least one AI coding tool, such as Claude Code, installed and signed in
- On Linux, a few extra system packages, listed in [Development](docs/development.md#build)

**Then run:**

```sh
git clone https://github.com/ismail-viva/tako
cd tako
cargo build --release
./target/release/tako-app
```

On Windows, the last line is `.\target\release\tako-app.exe`.

## Your first task

1. Start Tako and press **o** to open your project folder. It must be a git repo. Tako finds the
   branch, your tests and your AI tool by itself.

   ![The first run: open a project folder](docs/screenshots/first-run.png)

2. Look over what Tako picked, and change it if you like.
3. Type what you want in the box and press **Ctrl+Enter** (**Cmd+Enter** on a Mac). Later, **Ctrl+N**
   opens the same box from anywhere.
4. The agents start by themselves. Watch them on the **Dashboard**, or close the window.
5. When Tako asks in **Needs you**, read the changes and approve the merge. Your task is done.

The [getting started guide](docs/getting-started.md) shows every step with pictures.

## Common questions

**Does Tako have its own AI?**
No. Tako runs the AI tools on your computer with your own accounts. Those tools may cost money,
depending on your plan.

**Where is my code?**
Tako runs on your computer and works with the code there. The AI tools you choose send what they
need to their own companies, the same as when you use them without Tako.

**Can an agent break my project?**
Agents work on a separate copy of your code, on its own branch. Your main branch changes only after
the work passed your check command on a trial merge and you approved it. Agents are still programs
running on your computer, so choose their permissions with care. The check command also runs the
task's own code on your computer, before you approve the merge.

**Can Tako work without asking me?**
Yes, if you want. See [You are in control](#you-are-in-control). Merging by itself is off when you
start. Even at **Only when stuck**, a task waits for you if the Writer has a question.

## Words you will see

| Word | Meaning |
| --- | --- |
| **Agent** | An AI worker with one job, such as Developer or Tester |
| **Task** | One piece of work you want done |
| **Project** | The product you are working on |
| **Workspace** | One code folder (git repo) in a project |
| **Source** | A place tasks come from, such as GitHub or Slack |
| **Workflow** | The steps a task goes through, such as Plan → Build → Test → Review |
| **Merge** | Adding the finished work to your main code |
| **Delivery** | What happens when the work is finished: try the merge, ask you, merge, deploy |

## License

Tako is open source under the [Apache License 2.0](LICENSE), the same license as
[GPUI](https://gpui.rs), which draws its windows.

## Learn more

| Guide | What it helps you do |
| --- | --- |
| [Getting started](docs/getting-started.md) | Set up a project and finish your first task |
| [Using Tako](docs/using-tako.md) | Learn every screen and shortcut |
| [Workflows](docs/workflows.md) | See how tasks move, make your own steps, and read the known limits |
| [Configuration](docs/configuration.md) | Change projects, agents, limits, delivery and task sources |
| [CLI](docs/cli.md) | Use Tako from a terminal |
| [Development](docs/development.md) | Build, test and work on Tako itself |
