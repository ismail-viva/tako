# Tako

Tako is a desktop app that runs a team of coding agents (Claude Code, Codex, Gemini and others)
on your tasks. You describe the work; Tako plans it, gives each agent its own git worktree,
has the work tested and reviewed, and asks you before anything is merged.

![Tako Dashboard, dark theme](docs/screenshots/dashboard.png)

| | |
|---|---|
| ![Tasks board](docs/screenshots/tasks.png) | ![Inbox](docs/screenshots/inbox.png) |
| ![Task detail](docs/screenshots/task-detail.png) | ![Inbox, in Tako Light](docs/screenshots/inbox-light.png) |
| ![Projects and workspaces](docs/screenshots/projects.png) | ![Agents](docs/screenshots/agents.png) |
| ![Activity](docs/screenshots/activity.png) | ![Command palette](docs/screenshots/palette.png) |

Tako looks the same on macOS, Windows and Linux: a macOS-style window with traffic lights,
glass behind the sidebar and title bar where the OS can blur (macOS, Windows 11), light and
dark themes, and a status bar with the keys that work on each screen. Every action works with
the mouse and the keyboard. It bundles one font, JetBrainsMono Nerd Font, for code and icons
(with plain-text icons if it can't load); Settings › General picks the interface font and code
font from the fonts installed on your computer, and the interface size.

A Rust daemon (`takod`) owns every terminal session and the SQLite database. The GPUI desktop
app and the `tako` CLI talk to it over JSON-RPC on a local socket.

## Docs

- [Using Tako](docs/using-tako.md): the app's screens, with screenshots
- [CLI walkthrough](docs/cli-walkthrough.md): one task from request to merge with the CLI
- [State machines](docs/state-machines.md), [data model](docs/data-model.md) and [adapters](docs/adapters.md)
- [Architecture decisions](docs/adr/)

## Build

```sh
cargo build --release
./target/release/tako-app
```
