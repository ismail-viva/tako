# Tako

**Your own team of AI coding agents, in one desktop app. You say what you want. They build it. You approve it.**

[![CI](https://github.com/ismail-viva/tako/actions/workflows/ci.yml/badge.svg)](https://github.com/ismail-viva/tako/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/rust-1.100-orange)
![macOS | Windows | Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-blue)

![The Tako dashboard: what needs you, what is running and what is done](docs/screenshots/dashboard.png)

## What is Tako?

AI coding tools such as Claude Code, Codex and Gemini CLI can write code for you. Tako puts them to
work as a team.

You write a task in plain words, for example *"Add an Export button to the reports page"*. One
agent plans it, one writes the code, one tests it and one reviews it. Tako passes the work from one
to the next and shows you everything as it happens. When the work is ready, Tako asks you before it
adds anything to your project.

Think of it like a small software team: the agents do the work, and you are the boss.

## Why use Tako?

Using one AI tool in one terminal is easy. Using it for real work, all day, gets hard:

| Without Tako | With Tako |
| --- | --- |
| You tell the AI every next step: plan, build, test, fix | The steps run one after another by themselves |
| You keep many terminal windows open and lose track | One screen shows every task and every agent |
| The AI that wrote the code also says the code is good | A separate tester and reviewer check it |
| Two agents change the same files and break each other's work | Each task gets its own separate copy of the code |
| You keep checking if the AI is waiting for you | Every question waits for you in one list, **Needs you** |
| You are not sure what was changed, or when | Nothing is merged until you approve it |

## How it works

1. **You describe the task.** One line is enough. You can also bring in tasks from GitHub, GitLab,
   Slack or Planio.
2. **Tako writes it up properly.** The Writer agent reads your code and adds the goal, a checklist
   for "done", and which parts of your project need to change.
3. **You check the task.** Approve it, edit it or reject it.
4. **The agents do the work.** They plan, build, test and review. If a test fails, the work goes
   back to be fixed.
5. **You approve the result.** Say yes, ask for changes, or reject it.
6. **Tako finishes the job.** It merges the code and runs the check you set, such as your tests. It
   can also deploy the new version, if you set that up. If something fails, Tako stops and tells
   you why.

```mermaid
flowchart LR
    A["You describe<br/>a task"] --> B["Tako<br/>writes it up"]
    B --> C{"You<br/>approve?"}
    C -->|Yes| D["Agents plan, build,<br/>test and review"]
    D --> E{"You approve<br/>the result?"}
    E -->|Ask for changes| D
    E -->|Yes| F["Merged, checked<br/>and done"]
```

## What you get

- **A ready team.** Lead, Writer, Analyst, Developer, Tester and Reviewer come with Tako. You can
  change them or add your own.
- **The AI tools you already use.** Tako works with Claude Code, Codex, Gemini CLI, OpenCode, omp
  and pi. Different agents can use different tools.
- **You stay in control.** By default, you approve each new task you write and every merge.
- **You can see everything.** Watch each agent work live, type to it, or read what it did later.
- **More than one task at a time.** Tasks run side by side. You choose how many.
- **One task, many repos.** A task can change your backend and your frontend together. Both are
  merged only when both are ready.
- **Your way of working.** Use one of the eight built-in workflows, or make your own steps.
- **Work goes on in the background.** Close the Tako window and the agents keep working.
- **Clear usage numbers.** See how many tokens and how much time your agents use.
- **Keyboard or mouse.** Use whichever you like.

| | |
|---|---|
| ![Inbox](docs/screenshots/inbox.png) | ![Needs you](docs/screenshots/needs-you.png) |
| **Inbox:** check a new task before work starts | **Needs you:** every question and approval in one list |
| ![Task board](docs/screenshots/tasks.png) | ![Agent sessions side by side](docs/screenshots/sessions-split.png) |
| **Tasks:** see where every task is | **Sessions:** watch your agents work, side by side |

## Who is it for?

- **Developers** who want to hand over whole tasks, not only single questions.
- **Team leads and founders** who have more ideas than time.
- **Anyone with a code project** who can say clearly what they want. You need a little help from a
  terminal to install Tako. After that, you work in the app.

## Install

Tako is new and still changing, so there is no ready-made download yet. You build it on your own
computer.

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

1. Open **Projects** and add your project. Then add its code folder (Tako calls this a
   *workspace*). It must be a git repo.
2. Open **Settings › Agent CLIs** and check that Tako can find your AI tool.
3. Open **Agents** and check that your team uses that tool.
4. Press **Ctrl+N** (**Cmd+N** on a Mac) and write what you want.
5. Open **Inbox**, read the task and approve it.
6. Watch the agents work in **Sessions**.
7. When Tako asks in **Needs you**, approve the merge. Your task is done.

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
the work is approved, merged and passes the test command you set. Agents are still programs running
on your computer, so choose their permissions with care.

**Can Tako work without asking me?**
Yes, if you want. You can turn on automatic approval for tasks, for merges, or for both. Automatic
merging is off when you start.

## Words you will see

| Word | Meaning |
| --- | --- |
| **Agent** | An AI worker with one job, such as Developer or Tester |
| **Task** | One piece of work you want done |
| **Project** | The product you are working on |
| **Workspace** | One code folder (git repo) in a project |
| **Workflow** | The steps a task goes through, such as Plan → Build → Test → Review |
| **Merge** | Adding the finished work to your main code |

## Learn more

| Guide | What it helps you do |
| --- | --- |
| [Getting started](docs/getting-started.md) | Set up a project and finish your first task |
| [Using Tako](docs/using-tako.md) | Learn every screen and shortcut |
| [Workflows](docs/workflows.md) | See how tasks move, make your own steps, and read the known limits |
| [Configuration](docs/configuration.md) | Change projects, agents, limits, delivery and task sources |
| [CLI](docs/cli.md) | Use Tako from a terminal |
| [Development](docs/development.md) | Build, test and work on Tako itself |
