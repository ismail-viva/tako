<img src="crates/tako-app/assets/logo.svg" alt="The Tako logo" width="140">

# Tako

**A team of AI coding agents in one desktop app. You say what you want, they build it, you approve it.**

[![CI](https://github.com/ismail-viva/tako/actions/workflows/ci.yml/badge.svg)](https://github.com/ismail-viva/tako/actions/workflows/ci.yml)
![macOS | Windows | Linux](https://img.shields.io/badge/platform-macOS%20%7C%20Windows%20%7C%20Linux-blue)

![The Tako dashboard: what runs, what needs you and what is done](docs/screenshots/dashboard.png)

## Who is it for?

- **Developers** who want to hand over whole tasks, not type every next prompt.
- **Team leads and founders** with more ideas than time.
- **Anyone with a git repo** who can say clearly what they want.

Tako runs the AI coding tool you already use: Claude Code, Codex, Gemini CLI, OpenCode, omp or pi.

## Why use it?

One AI tool in one terminal is easy. Several of them, all day, is not. With Tako:

- **The steps run by themselves.** Agents plan, build, test and review, one after another.
- **Someone else checks the code.** A tester and a reviewer look at what the developer wrote.
- **Tasks don't collide.** Each one works on its own copy of your code, on its own branch.
- **Questions come to one place.** Everything that waits for you is in **Needs you**.
- **You approve the merge.** Tako first tries it on a copy and runs your tests there.
- **Work comes from where it is.** Type a task, or bring in GitHub, GitLab and Planio issues or Slack
  messages.

## How to use it

**1. Open your project folder.** Tako finds the branch, your tests and your AI tool. Change what you like.

![The project is ready for its first task](docs/screenshots/ready.png)

**2. Say what you want** and press **Ctrl+Enter** (**Cmd+Enter** on a Mac). One line is enough. A task
can change more than one repo, such as your backend and your frontend.

> Add CSV export to the orders page: a button that downloads the month as a file.

**3. Let the agents work.** Follow each step, watch an agent live and type to it, or close the window:
they keep going.

![A task's progress in the backend and the frontend](docs/screenshots/task-detail.png)

**4. Answer in Needs you.** Read the changes, then merge, ask for changes or reject.

![Needs you: a merge, checked and waiting for a yes](docs/screenshots/needs-you.png)

The pictures show made-up sample work. [Getting started](docs/getting-started.md) has every step.

## Install

You need [Git](https://git-scm.com) and one of the AI tools above, installed and signed in.

To get the app you see here, build it with [Rust](https://rustup.rs). Linux also needs
[a few packages](docs/development.md#build).

```sh
git clone https://github.com/ismail-viva/tako
cd tako
cargo build --release
./target/release/tako      # Windows: .\target\release\tako.exe
```

`tako` alone opens the app. With a command, such as `tako task new`, it is the
[command line](docs/cli.md).

The installers on [Releases](https://github.com/ismail-viva/tako/releases) are an older preview
(0.1.0-rc.1). Its screens look different, and this version can't open its database.

## Good to know

- **Agents are programs on your computer.** They run as you, so choose their permissions with care.
- **Your check command runs the task's code** on your computer, before you approve the merge.
- **AI tools use your own accounts.** They may cost money, and they send code to their makers as usual.
- **You choose when Tako asks:** only when stuck, before each merge (the default) or at every step.
- **Tako is new.** It has had little testing with real AI tools, so start with a small task.

## Guides

- [Getting started](docs/getting-started.md): your first task, then a project with two repos
- [Using Tako](docs/using-tako.md): every screen and its main keys
- [Configuration](docs/configuration.md): projects, agents, task sources, delivery
- [Workflows](docs/workflows.md): the steps a task goes through, and how to change them
- [Command line](docs/cli.md): Tako from a terminal
- [Development](docs/development.md): build and test Tako itself

## License

[Apache License 2.0](LICENSE)
