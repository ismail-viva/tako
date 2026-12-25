# Configuring Tako

Set everything in the app: in **Settings** (Ctrl+, or Cmd+, on a Mac), **Projects** and **Agents**. A change
applies at once. To set the same values from a terminal, see [the command line](cli.md#settings).

## When Tako asks you

![Settings: Automation](screenshots/settings-automation.png)

**Settings › Automation** has three levels. A project can have its own (`g` switches to it), and so can a
task (`A` on its page).

| Level | New task | Plan | Merge |
| --- | --- | --- | --- |
| Only when stuck | Starts | Goes on | Merges if the checks pass |
| Before merge (the default) | Starts | Goes on | Asks you |
| At every step | Asks you | Asks you | Asks you |

Questions, permission prompts and problems always reach you.

| Row | Default | What it does |
| --- | --- | --- |
| Review tasks from outside | on | Tasks from GitHub, GitLab, Planio and Slack wait for you, unless you trust the source |
| Tell me when a task is done | on | A system notification |
| Fix a failed merge or check by itself | 2 times | How often it goes back to the developer before you hear of it |
| Stage time limit | 2 hours | A stage that runs longer is stopped and tried again |
| Tasks running at once | 2 | Per project. The next task waits |
| Workflow stages at once | 8 | Across all projects |
| Profile for new tasks | balanced | How thorough the workflow is, and which models it uses |

## Projects and repos

In **Projects** (Ctrl+7), `n` opens a folder as a new project and `w` adds a repo to this one. Tako calls
a repo a **workspace**. Click a field on its card to change it:

| Field | What it does |
| --- | --- |
| Branch | Tasks start from it and merge into it |
| Verify | The check command. It must pass on a trial merge before Tako asks you. Left empty, Tako finds cargo, npm, pytest, go and make tests |
| About | What the Writer reads to decide which repos a task touches |

**Verify runs the task's own code on your computer, before you approve the merge.** For work you don't
trust, set it to a command that runs in a sandbox. It runs as a plain command, not through a shell.

## Agents

- **Agents** (Ctrl+8) is your team, shared by all projects. An agent has a role, an AI tool, a model, rules
  and permissions. It can have a cheaper model for Economy tasks and a stronger one for Performance.
- **Settings › Agent CLIs** has the AI tools: Claude Code, Codex, Gemini CLI, OpenCode, omp and pi. `t`
  tests one, and you can add your own.
- **Projects** decides who works where: `r` picks a role, then `1` to `9` the agents to try first.

## Task sources

Add one in **Projects › Sources**. `p` shows what it would import.

| Source | Imports | Sign-in |
| --- | --- | --- |
| GitHub | A repository's issues | the GitHub CLI (`gh`), signed in |
| GitLab | A project's issues | the GitLab CLI (`glab`), signed in |
| Slack | A channel's messages | a token in `TAKO_SLACK_TOKEN` |
| Planio | Issues on a `*.plan.io` site | a token in `TAKO_PLANIO_TOKEN` |

If Tako doesn't see a token you set in your shell, start Tako from that shell.

Imported tasks wait for you in **Needs you** before they start. **Auto-approve** on a source lets them
start by themselves. On a public repository, first set a label filter to a label only maintainers can add.
Without one, anybody who opens an issue puts your agents to work.

## Delivery

**Projects › Delivery** sets what happens around a merge. An empty row is skipped.

| Row | What it does |
| --- | --- |
| Health check | Runs in each repo after the merge. A failure blocks the task |
| Deploy command | Runs in each repo after the health check |
| Deploy environment | Given to the deploy command as `TAKO_DEPLOY_ENV` |
| Release tag | A tag on each merge commit. `{key}` is the task key |
| Target branch | The branch to merge into. Empty uses each repo's own |

## Task types and workflows

**Settings › Task types** says which workflow each type of task uses. **Settings › Workflows** changes the
workflows themselves; see [Workflows](workflows.md).

## Backups

**Settings › Data and daemon** makes and restores backups (`b` makes one now). Tako removes the activity,
transcripts and automatic backups of finished work after 90 days, unless you change it.
