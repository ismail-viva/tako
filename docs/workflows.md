# Workflows

How a task moves through Tako, where it waits for you, and how to change its steps. The built-in workflows
work as they are, so read this when you want something different.

## The life of a task

1. **You write a line, or a source brings one in.** The Writer turns it into a full task: goal, acceptance
   criteria, type, priority, repos, workflow and agents. With **Ask me first**, the Analyst asks you
   about the goal before that.
2. **It waits its turn.** It starts when there is room, the most urgent first.
3. **Agents work through the stages** in each repo, such as Plan, Build, Test and Review. They work one at
   a time, in the task's own copy of the repo and on its own branch.
4. **Tako tries the merge** on a copy and runs your check command.
5. **You approve, and it merges.** Then come the health check, deploy and release tag, if you set them.

If an agent goes quiet, Tako reminds it twice, then asks you. A session that ends too early starts again,
up to three times. Whatever stops a task for good becomes a **Problem** in Needs you, where you can try
again, send it back with a note, give it to another agent or cancel it.

## Approval gates

| Gate | When it waits for you |
| --- | --- |
| Task review | At every step, or when the task comes from outside or has a question |
| Plan | At every step |
| Permission prompt | When the agent's own AI tool asks. Its settings decide |
| Human Approval stage | Always, where a workflow has one |
| Merge | Before merge (the default) and at every step |

The levels are in [Configuration](configuration.md#when-tako-asks-you). The check, health check, deploy and
release tag run by themselves. A failed check goes back to the developer, up to twice; any other failure
stops the task.

The check runs the task's own code as you, outside the AI tool's permission rules and before you approve
the merge. For work you don't trust, set the check command to one that runs in a sandbox, or to `none`.

Your yes to a merge is for the commits you saw. If an agent commits after that, Tako asks again.

## Workflows in depth

### Three graphs, one per profile

A workflow has up to three graphs, and the task's **profile** picks one:

| Profile | For | What it changes |
| --- | --- | --- |
| **Economy** | Small or cheap work | Fewer agents, one more try after a failure |
| **Balanced** | Most work, and the default | Each role does its part, two more tries |
| **Performance** | Hard or risky work | More checks, three more tries |

The profile also picks each agent's model. Set it on a task, for a project or for everything. A run keeps
the profile and the workflow version it started with.

### Built-in workflows

Square brackets are a [group](#groups): one agent does those stages in one session. `*` marks an
[Open stage](#who-may-ask-whom).

| Workflow | Default for | Economy | Balanced | Performance |
| --- | --- | --- | --- | --- |
| Standard Development | Feature | [Analyze, Build] → Review | [Analyze, Plan] → Build → Test → Review → Validate | [Analyze, Plan] → Build → Test → Review* → Validate |
| TDD | Test | [Write Tests, Build] → Test | Analyze → Write Tests → Build → Test → Review | [Analyze, Plan] → Write Tests → Build → Test → Review* → Validate |
| Bug Fix | Bug Fix | [Reproduce, Regression Test] → Fix → Test | Analyze Bug → [Reproduce, Regression Test] → Fix → Test → Review (optional) | Analyze Bug → [Reproduce, Regression Test] → Fix → Test → Review* → Validate |
| Debug | Debug | [Reproduce, Investigate, Fix] → Validate | Analyze → Reproduce → [Investigate, Fix] → Validate | Analyze → Reproduce → [Investigate*, Fix] → Test → Review* → Validate |
| Refactoring | Refactor | [Analyze, Build] → Test | [Analyze, Plan] → Build → Test → Review | [Analyze, Plan] → Pin Behaviour → Build → Test → Review* |
| PR Review | Code Review | [Analyze Changes, Review Code, Write Feedback] → Human Approval (optional) | [Analyze Changes, Review Code] → Run Checks (optional) → Write Feedback → Human Approval (optional) | As Balanced, with a Second Review* by the Lead before the feedback |
| Quick Task | Hotfix, Documentation, Chore, Research | Build → Validate | [Analyze, Build] → Validate | [Analyze, Build] → Review* → Validate |
| Generic | Anything else | [Analyze, Build] → Validate | Analyze → Build → [Test, Validate] | [Analyze, Plan] → Build → Test → Review* → Validate |

A failed check goes back to be fixed, as often as the profile allows. Then the task asks you. In PR Review,
problems go into the feedback instead.

### Stages, groups and edges

- **Stage:** one step, with a type, a role, instructions, retries and a time limit. An optional one can be
  skipped.
- <a id="groups"></a>**Group:** stages that one agent does in order, in one session.
- **Edge:** an arrow: where the work goes next, and what the next stage is told. It is taken on pass, on
  fail or on a named result.

| Edge | What it does |
| --- | --- |
| Hand-off | Gives the work to the next stage (**Only hand over** in the editor) |
| Collaborate | The same, and both agents may ask each other (**Can ask each other**) |
| Continue | The next stage inside a group |

A Validate stage at the end waits until every repo of the task gets there, so it checks the whole change.

### The editor

![A workflow with its three profiles](screenshots/settings-workflows.png)

**Settings › Workflows** shows each workflow at once: its three profiles under each other, where the work
goes when a check fails, and below them what the selected stage does, gets and passes on.

The built-in ones are read only. To change one:

1. Press `d` for your own copy, or `D` for a copy for the current project only.
2. Add stages (`n`) and hand-offs (`e`), and change the selected one in the details (Enter).
3. Press `t` for a dry run of the path a task would take.
4. Press Ctrl+Enter to save. It is kept for you, and tasks don't use it yet.
5. Press Ctrl+Shift+Enter to publish. Tako shows what is wrong if the workflow can't run.

Nothing is saved until you say so, and `u` takes a change back. Tako asks before it closes with changes
that aren't saved; a crash loses them. New tasks use the version you published last, and running ones keep
theirs. Every key is in [Using Tako](using-tako.md#workflows).

### What a stage receives

A stage gets what the edge into it says, and nothing else. Tako's own text sends the first stage the whole
task, and later ones the goal, the criteria and what the stage before passed on. The Progress tab shows
what each stage received, word for word.

**Pass on more.** List named fields under a stage's **What it passes on**, as `key: what to write`. Put `;` between
them, and `!` after a key that can't be left out:

```text
how_to_test!: How to check it; risks: What to watch
```

**Write your own text.** Select the arrow or the stage, go to **What it gets** and press Enter. `{{` lists the
placeholders, `p` shows it as the agent will read it, and `r` brings Tako's text back.

| Placeholder | What it stands for |
| --- | --- |
| `{{task.title}}`, `{{task.goal}}`, `{{task.acceptance_criteria}}`... | One field of the task: key, title, type, priority, description, goal, scope, acceptance_criteria, definition_of_done, risks, pinned_notes |
| `{{task.ask}}` | The goals, or the description when there are none |
| `{{task.brief}}` | The whole task |
| `{{prev.summary}}`, `{{prev.how_to_test}}`... | What the stage or group before said: stage, agent, summary, failure, artifacts, result, and each field it passes on |
| `{{stages.plan.summary}}`... | The same for any stage, by its key |
| `{{stage.name}}`, `{{stage.attempt}}`, `{{stage.last_failure}}` | This stage, and why it failed last time |
| `{{agent.name}}`, `{{agent.handle}}`, `{{agent.role}}` | The agent receiving it |
| `{{next.stage}}`, `{{next.agent}}` | The stage or group the edge leads to, and who runs it |
| `{{team.workspace}}`, `{{team.full}}` | Every agent on the task, in this workspace or in all of them, with role and handle |
| `{{workflow.stages}}`, `{{workflow.others}}` | Every stage and how it stands; the task's other workspaces |
| `{{workspace.name}}`, `path`, `branch`, `base`; `{{project.name}}` | Where the work is |

A paragraph whose placeholders are all empty is left out with its heading.

### Who may ask whom

Agents may message each other with `tako ask` and `tako send`, but only on the same task. A reply is always
allowed. Otherwise:

- Anyone may ask the Lead of their own repo, and the Leads of a task may ask each other.
- Stages joined by a **Collaborate** edge may ask each other.
- An **Open stage** may ask anyone on the task (its **Can ask** says so).

A message never moves the workflow. Only a finished or failed stage does. How agents are told to work
together is in **Settings › Prompt templates**, under Agent Collaboration.

### Roles and stage types of your own

In **Settings › Workflows**, under the workflows, open **Roles** or **Stage types**: `n` makes one and `d`
copies one.
Give a role to an agent and to the stages it should run. A stage type holds instructions and the fields it
passes on.

### How a task picks its workflow

The first match wins: the task's own choice, its source, the project's choice for that repo, the repo, the
project, the task type, and then Generic. **Settings › Task types** shows and changes them.

## Known limitations

Tako is pre-release. You are most likely to meet these:

- Merges are always merge commits, and branch names follow Tako's own pattern.
- You can't edit a task's labels or repos by hand once it is written. Rewrite can change its repos.
- Tako reads an AI tool's prompt from its terminal, so an update of that tool can hold a job back. Needs you
  says so, and **Settings › Agent CLIs** has the patterns.
- Installers aren't signed yet, and there is no system tray or VoiceOver support.
