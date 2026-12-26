# Changelog

What changed in each version of Tako. The newest comes first.

## Unreleased

### A new logo, and `tako` opens the app

- **A new logo** in the app, on its icon and in the docs. The octopus is still there to pick for an agent.
- **`tako` alone opens the app,** or brings it to the front, and gives the terminal back. With a command
  it is the command line, as before. In an agent's session it lists the commands and opens nothing.
- **Opening Tako twice on Linux** no longer leaves a process behind.

### Workflows

- **Three sizes of every workflow.** A task's profile, Economy, Balanced or Performance, picks the graph
  it runs and the model of each agent. Set it on a task, for a project or for everything.
- **A page that shows a whole workflow at once.** Settings, Workflows opens on your first workflow, with
  its three profiles under each other, where the work goes when a check fails, and what the selected
  stage does, gets and passes on. `j` and `k` go through the rest.
- **A graph editor.** Make a copy of a built-in workflow and add stages, groups and hand-offs between
  them, with the text the next agent gets. Its keys can be changed.
- **Undo, redo, and saving when you say so.** `u` and Ctrl+R go back and forth. Ctrl+Enter saves for you
  only, Ctrl+Shift+Enter publishes to new tasks, and Tako asks before it closes with changes that
  aren't saved.
- **The eight built-in workflows are drawn anew.** A failed check now goes back to be fixed in all of
  them but PR Review, where the problems go into the feedback. Your copies and running tasks keep
  what they had.
- **Agents ask who they work with.** An agent may message the agents its workflow connects it to, and its
  Lead. A reply is always allowed.
- **Your own roles and stage types,** listed under the workflows.

### Start with a new database

- **This version can't open a database or a backup from 0.1.0-rc.1 or earlier.** Tako says so, names
  the file and leaves it as it is. [How to start again](docs/development.md#starting-with-a-new-database).
- **Nothing from before is carried along:** the history of the first pipeline, workflow graphs in the
  earlier format and settings files with entries Tako no longer has.

### Watch mode

- **One way to read a session.** The separate transcript screen is gone: every session, running or
  stopped, reads in its own pane. `T` and the Transcript button went with it.
- **Easier to read.** Prompts, replies, summaries, thinking, tool calls, edits, commands, outputs and
  failures each have their own look.
- **`f` picks what shows,** in a list you move through with `j` and `k`, tick with Space and apply
  with Enter. It starts on prompts, agent outputs and summaries.
- **`g g` and `G`** go to the first and the newest entry, exactly as `0` and `$` do.
- **Moved keys:** `g t` and `g T` change the agent's session (they were `l` and `h`), `g f` opens an
  entry's file (it was `o`). The tool (`t`) and file (`p`) filters are gone; search finds both.

## 0.1.0-rc.1 - 2026-12-24

The first version you can install. It is a release candidate: try it, but keep a copy of what
matters to you.

### What Tako does

- **A team of agents.** Tako runs the AI coding tools you already have (Claude Code, Codex, Gemini
  CLI, OpenCode, omp and pi) as a team that plans, builds, tests and reviews.
- **Tasks from where you work.** GitHub, GitLab, Slack, Planio, or written in Tako.
- **Workflows you can change.** Eight come ready; copy one, or build your own.
- **Delivery.** Merge and verify, health check, deploy and release tag, per project.
- **You decide.** Tako asks before work starts and before each merge, unless you turn that off.
- **Everything on one screen.** Dashboard, board, live terminals side by side, and a page to read
  what an agent did, on Linux, macOS and Windows.

### Install

| System | File |
| --- | --- |
| Debian, Ubuntu | `tako_0.1.0-rc.1_amd64.deb`, then `sudo apt install ./tako_*.deb` |
| Other Linux (glibc 2.35 or newer) | `tako-0.1.0-rc.1-linux-x86_64.tar.gz`, unpack it and run `./install.sh` |
| macOS 11 or newer, Apple silicon and Intel | `Tako-0.1.0-rc.1.dmg`, drag Tako to Applications |
| Windows 10 or 11 | `Tako-0.1.0-rc.1-setup.exe` |

You also need Git and at least one AI coding tool, installed and signed in. Linux needs a Vulkan
driver.

### Good to know

- **The files aren't signed,** so macOS and Windows warn you the first time. On a Mac, open
  **System Settings › Privacy & Security** and choose **Open Anyway**. On Windows, choose **More
  info**, then **Run anyway**.
- **Real agent tools are lightly tested.** Tako's own checks run with scripted stand-ins for the
  AI tools. If Tako misses that a tool is waiting for you, **Settings › Agent CLIs** has the
  patterns it looks for.
- **Agents run as you.** They can reach what your own user can, so choose their permissions with
  care.
- **Updates go one way.** A new version updates Tako's database when it first starts, and an older
  one can't open it after that. Press **b** in **Settings › Data and daemon** first to make a backup.
- More is under [Known limitations](docs/workflows.md#known-limitations).
