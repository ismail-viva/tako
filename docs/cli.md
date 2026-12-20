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

# 3. How each repo proves a change works (run as argv, never through a shell)
tako config set verify.command "cargo test" --workspace be
tako config set verify.command "npm test"   --workspace fe

# 4. Run new tasks on workflows
tako config set automation.workflow_engine true --project SHOP

# 5. Ask for something
tako task new --project SHOP "Add CSV export to the reports page"
#   --workspace be --workspace fe   pick the repos yourself (else intake picks)
#   --priority 1                    0 is urgent, 4 is low
#   --after SHOP-7                  wait for another task first
```

Inbox decisions and approvals have no CLI yet; make them in the app.

## Settings

`tako config set KEY VALUE [--project P | --workspace W | --agent A]` sets a value (no scope
means global), and `tako config get KEY` shows the value and the scope it comes from. Every
change applies at once. `tako config export` prints settings, keybindings, themes and templates
as TOML, and `tako config import FILE` applies such a file (`--dry-run` shows the changes first).

| Setting | Default | What it does |
| --- | --- | --- |
| `automation.workflow_engine` | `false` | New tasks go through intake and run on workflows |
| `automation.auto_merge` | `false` | Skip the merge approval |
| `automation.max_active_stages` | `8` | Workflow stages running at once, across all projects |
| `automation.max_parallel_tasks` | `2` | Tasks running at once per project |
| `automation.notify_on` | approval, blocker, clarification, failure | What gets a system notification |
| `verify.command` | `make test` | Verification in the merged checkout, per workspace |
| `delivery.health_command` | empty | Health check after the merge |
| `delivery.deploy_command` | empty | Deploy after the health check |
| `delivery.deploy_env` | empty | Passed to the deploy as `TAKO_DEPLOY_ENV` |
| `delivery.release_tag` | empty | Tag on each merge commit; `{key}` is the task key |

## Commands for you

| Command | Does |
| --- | --- |
| `tako project create name=… key_prefix=…` | Create a project (`tako project list` lists them) |
| `tako workspace add --project P --name N --short-code C PATH` | Add a repo to a project |
| `tako agent list` | List agents (and create, update or retire them) |
| `tako task new --project P "goal"` | Create a task |
| `tako config get`, `set`, `export`, `import` | Settings and the config file |
| `tako mode …` | Work mode templates (older pipeline) |
| `tako log KEY` | What a task's agents said and did |
| `tako daemon status`, `restart`, `logs` | The takod daemon |

## Commands agents use

Agents run these inside their Tako session, which gives them their own token.

| Command | Does |
| --- | --- |
| `tako whoami`, `tako who` | This session, and the team on its task |
| `tako intake submit JSON` | Submit the intake proposal: type, workspaces, workflow and agents, criteria, priority, questions |
| `tako stage done TEXT [--result NAME] [--artifact PATH]` | Finish the running workflow stage |
| `tako stage fail TEXT` | Fail it; the workflow retries or follows its fail path |
| `tako send`, `ask`, `inbox`, `ack`, `reply` | Messages between agents and you |
| `tako claim`, `claims`, `release` | File claims in a shared worktree |
| `tako status`, `note`, `done` | Progress notes |
| `tako task`, `work`, `assign`, `unassign`, `check`, `approval` | Planning, checks and decisions (older pipeline) |

## More

- [CLI walkthrough](cli-walkthrough.md): one task through the older fixed pipeline with only the
  CLI
- `cargo xtask e2e workflow_two_repos` runs a be and fe task through the workflow engine headless,
  from `tests/e2e/workflow_two_repos.toml`
