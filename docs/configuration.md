# Configuring Tako

Everything here is set in the app, in **Settings** (Ctrl+, or Cmd+, on a Mac) and on the
**Projects** and **Agents** screens. Every change goes to Tako's service at once and applies the
next time it is used: there is nothing to save or restart. To set the same values from a
terminal, see [the tako CLI](cli.md#settings).

![Settings: Automation](screenshots/settings.png)

## Scope

Many settings can be set globally or for one project; on Automation and Delivery, `g` switches
the scope between Global and the current project, and each row says where its value comes from.
Per-repo values (branch, verify command, merge target, health check, deploy) live on the
workspace cards in **Projects**.

## Projects and workspaces

In **Projects** (Ctrl+7): `a` adds a project, `w` adds a workspace (a git repo: path, name, short
code, branch, verify command, and an About text the planner reads), `+` and `-` set how many tasks
run at once, and `r` then `1` to `9` choose the agents the project tries first for each role.
Click any field on a workspace card to change it.

## Agents and agent CLIs

- **Settings › Agent CLIs:** the coding agents Tako can drive. Claude Code, Codex, Gemini CLI,
  OpenCode, omp and pi are built in; `t` test launches one, and you can edit, duplicate or add
  CLIs.
- **Agents** (Ctrl+8): your team, shared by all projects. `n` adds an agent with a name, role
  (planner, developer, tester, reviewer, designer or custom) and CLI. Its tabs set the model,
  extra arguments, rules, permissions and how many sessions it may run at once. `d` disables an
  agent so it gets no new work.

## Automation

**Settings › Automation** holds the switches and limits:

| Row | Default | What it does |
| --- | --- | --- |
| Run new tasks on workflows | off | New tasks go through intake and run on workflows. Turn it on to use everything in [Workflows](workflows.md). |
| Merge without my approval | off | Skips the merge approval |
| Queueing, agent picking and plan approval switches | | Used by the older fixed pipeline |
| Tasks running at once, stages running at once, retries, stall time | | Limits, each with its range |

## Task types and workflows

- **Settings › Task types:** the types tasks can have (Feature, Bug Fix, Debug, Refactor, Hotfix,
  Code Review, Documentation, Test, Chore, Research, or your own), and the workflow each type uses
  globally, per project, per workspace and per source.
- **Settings › Workflows:** the built-in workflows and your own, with the builder, graph view,
  dry run and versioned publishing. See [Workflows](workflows.md#workflows-in-depth).

## Delivery

**Settings › Delivery** sets what happens after you approve a merge. Leave a row empty to skip it.

| Row | What it does |
| --- | --- |
| Health check | Runs in each repo after the merge; a failure blocks the task |
| Deploy command | Runs in each repo after the health check |
| Deploy environment | Given to the deploy command as `TAKO_DEPLOY_ENV` |
| Release tag | Tag on each merge commit; `{key}` is the task key |

Each workspace's **Verify** command runs in the merged checkout before any branch moves.

## Task sources

Besides manual tasks, Tako can import work. Add sources in **Settings › Sources**; press `p` to
preview what a source would import.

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

## The rest of Settings

General (theme, fonts, interface size, open at login), Prompt templates, Work modes, Sessions and
terminal, Watch and transcripts, Keybindings (Vim or Mac preset, any key can be changed), Themes,
and Data and daemon (backups, restore, export, restart). Each is described in
[Using Tako › Settings](using-tako.md#settings).
