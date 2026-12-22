# Tako

**A desktop app that runs a team of AI coding agents on your tasks, and asks you before anything lands.**

[![CI](https://github.com/ismail-viva/tako/actions/workflows/ci.yml/badge.svg)](https://github.com/ismail-viva/tako/actions/workflows/ci.yml)
![Rust](https://img.shields.io/badge/rust-1.100-orange)
![macOS | Windows | Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-blue)

You describe the work. Tako works out which repos it touches, runs it through a workflow you
control, gives each agent its own terminal and git worktree, and merges nothing until you approve.

![Tako's task board](docs/screenshots/tasks.png)

## 💡 Why Tako

- **A real team, not one chat.** Lead, writer, developer, tester and reviewer agents, each in its own
  live terminal you can watch, type into or read as a transcript.
- **Your agents, your workflows.** Drives Claude Code, Codex, Gemini CLI, OpenCode and others,
  through eight built-in workflows or ones you build and version yourself.
- **Many repos, one task.** A task can span a backend and a frontend; each repo runs its own track
  side by side, and both merge together.
- **You stay in charge.** You review every new task, approve every merge, and Tako verifies,
  health checks and deploys only after that.
- **Keyboard first, mouse friendly.** Every action has a key and a click, on macOS, Windows and
  Linux.

## 📦 Install

Tako is built from source for now. You need Rust (the toolchain in `rust-toolchain.toml`) and at
least one agent CLI installed and signed in, such as Claude Code. Linux also needs a few system
libraries, listed in [Development](docs/development.md).

```sh
git clone https://github.com/ismail-viva/tako
cd tako
cargo build --release
./target/release/tako-app
```

## 🚀 How to use Tako

All in the app:

1. **Projects:** add a project (Shop) and its repos as workspaces, for example **be** (verify:
   `cargo test`) and **fe** (verify: `npm test`).
2. **Agents:** a team is built in (lead, writer, analyst, developer, tester, reviewer). Pick its agent
   CLI, or add your own.
3. **Ctrl+N:** describe a task, for example "Add CSV export to the reports page", on be and fe.
   The Writer turns it into a complete task, or pick **Goal** to be asked about it first.
4. **Inbox:** check the written task (goals, criteria, repos, workflow, agents) and approve it.
5. **Watch** the Lead start and each stage hand over to the next, then **approve the merge** in
   Needs you. Tako merges, verifies and marks the task Done.

The [getting started guide](docs/getting-started.md) walks through exactly this, screen by screen.

## 🔄 How it works

```
Inbox  →  Ready  →  In Progress  →  Awaiting Approval  →  Done
 you       Tako      agents run       you approve          merged, verified,
 approve             the stages       the merge            deployed
```

Each repo of a task runs its own workflow, such as Analyze → Plan → Build → Test → Review →
Validate, where a failed test goes back to Build. If anything fails for good, the task is Blocked
until you decide. See [Workflows, lifecycle and approval gates](docs/workflows.md).

| | |
|---|---|
| ![Inbox](docs/screenshots/inbox.png) | ![Needs you](docs/screenshots/needs-you.png) |
| ![Task detail](docs/screenshots/task-detail.png) | ![Agent sessions side by side](docs/screenshots/sessions-split.png) |

## ⚙️ How to configure Tako

Everything is in the app and applies at once:

- **Projects and Agents:** repos, verify commands, your team and who each project tries first.
- **Settings › Workflows and Task types:** build workflows and pick which one each task type uses.
- **Projects › Delivery:** health check, deploy command and release tag after a merge.
- **Projects › Sources:** import tasks from GitHub, GitLab, Slack or Planio.
- **Settings › Automation:** limits, or merge without your approval.

Details are in [Configuring Tako](docs/configuration.md).

## 📚 Documentation

| Guide | What's in it |
| --- | --- |
| [Getting started](docs/getting-started.md) | A Shop project with be and fe, from setup to a task that is Done |
| [Using Tako](docs/using-tako.md) | Every screen and its keys, with screenshots |
| [Workflows](docs/workflows.md) | The task lifecycle, approval gates, built-in workflows, the builder, known limitations |
| [Configuration](docs/configuration.md) | Projects, agents, automation, task types, delivery and sources |
| [CLI](docs/cli.md) | Set up and script Tako from a terminal |
| [Development](docs/development.md) | Building, testing and the architecture |
