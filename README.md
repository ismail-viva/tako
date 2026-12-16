# Tako

Tako is a desktop app that runs a team of coding agents (Claude Code, Codex, Gemini and others)
on your tasks. You describe the work; Tako plans it, gives each agent its own git worktree,
has the work tested and reviewed, and asks you before anything is merged.

![Tako Dashboard](docs/screenshots/dashboard.png)

![Needs you](docs/screenshots/needs-you.png)

![A session's terminal](docs/screenshots/sessions-terminal.png)

A Rust daemon (`takod`) owns every terminal session and the SQLite database. The GPUI desktop
app and the `tako` CLI talk to it over JSON-RPC on a local socket.

## Docs

- [Using Tako](docs/using-tako.md): the app's screens, with screenshots
- [CLI walkthrough](docs/cli-walkthrough.md): one task from request to merge with the CLI
- [State machines](docs/state-machines.md) and [adapters](docs/adapters.md)
- [Architecture decisions](docs/adr/)

## Build

```sh
cargo build --release
./target/release/tako-app
```

Tako is in active development; PROGRESS.md tracks the build.
