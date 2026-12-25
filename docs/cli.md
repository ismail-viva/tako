# The tako CLI

Everything the Tako app does goes through `takod`, and the `tako` CLI talks to the same daemon.
Use it to script a setup, to run Tako on a machine without the app, or to see what agents can
call from inside their sessions. For the app, start with the [README](../README.md).

`tako --help` and `tako <command> --help` list every flag; `--json` prints results as JSON.

## Set up a project from the terminal

The same Shop project the README builds in the app, with a backend (`be`) and a frontend (`fe`):

```sh
# 1. A project and its repos (one workspace per git checkout)
tako project create name=Shop key_prefix=SHOP
tako workspace add --project SHOP --name Backend  --short-code be ~/code/shop-api
tako workspace add --project SHOP --name Frontend --short-code fe ~/code/shop-web

# 2. Your agent CLIs and agents ([[cli_adapter]] and [[agent]] tables; see the example in
#    tests/e2e/workflow_two_repos.toml)
tako config import team.toml

# 3. How each repo proves a change works (run as argv, never through a shell). Optional: Tako
#    finds cargo, npm, pytest, go and make test by itself, and asks when it finds nothing
tako config set verify.command "cargo test" --workspace be
tako config set verify.command "npm test"   --workspace fe

# 4. Ask for something
tako task new --project SHOP "Add CSV export to the reports page"
#   --workspace be --workspace fe   pick the repos yourself (else the Writer picks)
#   --ask                           have the Analyst ask you about the goal first
#   --priority 1                    0 is urgent, 4 is low
#   --after SHOP-7                  wait for another task first
#   --autonomy every_step           when Tako asks you: when_stuck, before_merge or every_step
```

`tako approve KEY` says yes to whatever the task asks you: its merge, its plan, or a new task's
review. When it asks more than one thing the command lists them, and `--pick N` takes one.
`--changes "what to change"` sends the work back with a note, and `--reject` says no. `tako retry
KEY` tries a stuck task again, and `tako cancel KEY` stops a task for good.

## Settings

`tako config set KEY VALUE [--project P | --workspace W | --agent A]` sets a value (no scope
means global), and `tako config get KEY` shows the value and the scope it comes from. Every
change applies at once. `tako config export` prints settings, keybindings, themes and templates
as TOML, and `tako config import FILE` applies such a file (`--dry-run` shows the changes first).

| Setting | Default | What it does |
| --- | --- | --- |
| `automation.autonomy` | `before_merge` | When Tako asks you: `when_stuck`, `before_merge` or `every_step` (new tasks, plans and merges) |
| `automation.review_outside` | `true` | You approve tasks from GitHub, GitLab, Slack and Planio before they start |
| `automation.send_backs` | `2` | How often a merge that clashes, or fails its check, goes back to its agent before you are asked |
| `automation.stage_timeout_minutes` | `120` | How long a stage may run when its workflow doesn't say |
| `automation.max_active_stages` | `8` | Workflow stages running at once, across all projects |
| `automation.max_parallel_tasks` | `2` | Tasks running at once per project |
| `automation.profile` | `balanced` | Profile new tasks run on: `economy`, `balanced` or `performance` |
| `automation.notify_on` | approval, blocker, clarification, done | What gets a system notification |
| `verify.command` | empty | The command that checks each merge, per workspace (empty: the one Tako finds in the repo; `none`: no check) |
| `delivery.health_command` | empty | Health check after the merge |
| `delivery.deploy_command` | empty | Deploy after the health check |
| `delivery.deploy_env` | empty | Passed to the deploy as `TAKO_DEPLOY_ENV` |
| `delivery.release_tag` | empty | Tag on each merge commit; `{key}` is the task key |
| `delivery.target_branch` | empty | Branch a task merges into (empty: the workspace's default branch) |
| `data.keep_days` | `90` | Days Tako keeps the activity, transcripts and automatic backups of finished work; `0` keeps everything |
| `task.writer`, `task.analyst` | empty | Code name of the agent that writes tasks, and of the one that asks first (empty: the built-in ones) |

The `delivery.*` settings above belong to a project: set them with `--project`, or `--workspace` to
override one repo (not the release tag).

## Commands for you

| Command | Does |
| --- | --- |
| `tako project create name=… key_prefix=…` | Create a project (`tako project list` lists them) |
| `tako workspace add --project P --name N --short-code C PATH` | Add a repo to a project |
| `tako agent list` | List agents (and create, update or retire them) |
| `tako task new --project P "goal" [--ask] [--profile NAME]` | Create a task; the Writer completes it, or with `--ask` the Analyst asks you first. `--profile` is economy, balanced or performance |
| `tako task rewrite KEY ["what to change"] [--ask]` | Have a task that hasn't started rewritten |
| `tako approve KEY [--changes TEXT \| --reject] [--pick N]` | Decide what a task asks you |
| `tako retry KEY`, `tako cancel KEY` | Try a stuck task again, or stop a task for good |
| `tako stage approve\|reject KEY [--workspace W] [--note TEXT]` | Decide a Human Approval stage that waits for you |
| `tako config get`, `set`, `export`, `import` | Settings and the config file |
| `tako log KEY` | What a task's agents said and did |
| `tako daemon status`, `stop`, `restart`, `logs` | The takod daemon |

## Commands agents use

Agents run these inside their Tako session, which gives them their own token.

| Command | Does |
| --- | --- |
| `tako whoami`, `tako who` | This session, and the team on its task: whom it can ask, and whom it can only reply to |
| `tako intake submit JSON` | Submit the written task: title, description, goals, criteria, type, workspaces, workflow and agents, priority, questions |
| `tako stage done TEXT [--pass KEY=TEXT] [--result NAME] [--artifact PATH]` | Finish the running workflow stage; `--pass` fills in a field the stage passes on |
| `tako stage fail TEXT` | Fail it; the workflow retries it or follows its edge on fail |
| `tako send`, `ask`, `inbox`, `ack`, `reply` | Messages between agents and you; the workflow decides [who may ask whom](workflows.md#who-may-ask-whom) |
| `tako status`, `note`, `done` | Progress notes |
| `tako check pass\|fail` | Record a check result (test, build, lint, review) on the task |
| `tako approval clarify\|blocker` | Ask you a question, or raise a blocker, while a stage runs |

## More

- `cargo xtask e2e workflow_built_in_agents` runs a task from one line to merged with only the
  built-in agents
- `cargo xtask e2e workflow_two_repos` runs a be and fe task through the workflow engine headless,
  from `tests/e2e/workflow_two_repos.toml`
