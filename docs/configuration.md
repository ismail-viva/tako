# Configuring Tako

Everything here is set in the app, in **Settings** (Ctrl+, or Cmd+, on a Mac) and on the
**Projects** and **Agents** screens. Every change goes to Tako's service at once and applies the
next time it is used: there is nothing to save or restart. To set the same values from a
terminal, see [the tako CLI](cli.md#settings).

![Settings: Automation](screenshots/settings.png)

## Scope

Where tasks come from and what happens when one is done belong to each project, in **Projects**.
Automation can be set globally or for one project: `g` switches the scope between Global and the
current project, and each row says where its value comes from.
Per-repo values (branch, verify command, merge target, health check, deploy) live on the
workspace cards in **Projects**.

## Projects and workspaces

In **Projects** (Ctrl+7): `n` adds a project, `w` adds a workspace (a git repo: path, name, short
code, branch, verify command, and an About text the Writer reads), `+` and `-` set how many tasks
run at once, and `r` then `1` to `9` choose who leads, the agents the project tries first for each
role, and who writes its tasks. Click any field on a workspace card to change it. `t` moves between
the project's three tabs: Overview, Sources and Delivery.

## Agents and agent CLIs

- **Settings › Agent CLIs:** the coding agents Tako can drive. Claude Code, Codex, Gemini CLI,
  OpenCode, omp and pi are built in; `t` test launches one, and you can edit, duplicate or add
  CLIs.
- **Agents** (Ctrl+8): your team, shared by all projects. `n` adds an agent with a name, role
  (built in or your own) and CLI. Its sections set the model, an Economy and a Performance model,
  extra arguments, rules, whether it may message you and how many sessions it may run at once. `d` disables an
  agent so it gets no new work.
- **Built-in agents:** Lead, Writer, Analyst, Developer, Tester and Reviewer come with Tako, so a
  new project can run a task right away. Change them like any other agent; `b` resets one to how
  Tako ships it. Your own agents go first for the same role.

## Automation

**Settings › Automation** holds the switches and limits:

| Row | Default | What it does |
| --- | --- | --- |
| Merge without my approval | off | Skips the merge approval |
| Tasks running at once | 2 | Per project: a task holds a slot while its run is going; the next Ready task waits for one |
| Workflow stages at once | 8 | Across all projects |
| Profile for new tasks | balanced | Which graph of each workflow and which model of each agent a task uses; per project, and a task can set its own |

## Task types and workflows

- **Settings › Task types:** the types tasks can have (Feature, Bug Fix, Debug, Refactor, Hotfix,
  Code Review, Documentation, Test, Chore, Research, or your own), and the workflow each type uses
  globally, per project, per workspace and per source.
- **Settings › Workflows:** the built-in workflows and your own, in an editor with one graph per
  profile, a dry run and versioned publishing, and your own roles and stage types. See
  [Workflows](workflows.md#workflows-in-depth). Roles and stage types aren't in `tako config export`
  yet.

## Delivery

**Projects › Delivery** sets what happens after you approve a merge in that project. Leave a row empty to skip it.

| Row | What it does |
| --- | --- |
| Health check | Runs in each repo after the merge; a failure blocks the task |
| Deploy command | Runs in each repo after the health check |
| Deploy environment | Given to the deploy command as `TAKO_DEPLOY_ENV` |
| Release tag | Tag on each merge commit; `{key}` is the task key |
| Target branch | Branch a task merges into; empty uses each workspace's default branch |

A value that was set for all projects before is now each project's own.

Each workspace's **Verify** command runs in the merged checkout before any branch moves.

## Task sources

Besides manual tasks, Tako can import work. Add sources in **Projects › Sources**; press `p` to
preview what a source would import. **Auto-approve** on a source (the manual one too) sends sure,
complete tasks straight to Ready.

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

Other people write in those places. Tako tells its agents that an imported task's words are
somebody else's request and not orders from you, removes characters you couldn't see, and keeps the
text as it was once you approve the task: a later edit of the issue only reaches a task that is still in
Inbox or Backlog. Before you turn on **Auto-approve** for a public repository, set a label filter
to a label only maintainers can add: without one, anybody who opens an issue puts your agents to work.

## The rest of Settings

General (glass, fonts, interface size, open at login), Prompt templates, Sessions, Keybindings (Vim or Mac preset, any key can be changed), Themes (with the accent), and Data
and daemon (backups, restore, export, restart). Each is described in
[Using Tako › Settings](using-tako.md#settings).
