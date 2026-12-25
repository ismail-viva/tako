# Workflows, lifecycle and approval gates

How a task moves through Tako, where it waits for you, and how to shape the workflows it runs. The [getting started guide](getting-started.md) walks one task through all of it.

## The task lifecycle

Every task sits in one of eight columns on the Tasks board. Workflow stages show on the card (one
chip per workspace) and never become columns of their own.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Inbox: created (manual or a source)
    Inbox --> Ready: written, or you start it
    Inbox --> Backlog: you defer it, or it has open questions
    Backlog --> Ready: you approve
    Ready --> InProgress: the first stage starts
    InProgress --> AwaitingApproval: every track done
    AwaitingApproval --> InProgress: you request changes, or the merge fails
    AwaitingApproval --> Done: tried, checked, approved and merged
    InProgress --> Blocked: a stage fails for good
    AwaitingApproval --> Blocked: delivery fails
    Blocked --> InProgress: you try again or send it back
    Inbox --> Archived: rejected or a duplicate
    Done --> Archived
    Archived --> Backlog: you un-archive
    Archived --> Done: you un-archive finished work
```

The board shows these in five columns, by who is at it:

| Column | What is in it |
| --- | --- |
| Backlog | Being written, parked, or not started by you yet |
| Queued | Ready; it starts when there is room, or when the tasks it waits for are done |
| Running | Agents are at work, or Tako is trying the merge, merging or deploying |
| Needs you | It asks you something: a review, a question, a plan, a merge or a problem |
| Done | Merged and delivered (the board keeps a week) |

A card says in words why it is where it is. Archived tasks (cancelled, duplicates and old work) are
hidden until you ask for them.

## Writing a task

You type a line or a page; an agent turns it into a complete task: title, description, goals,
acceptance criteria, definition of done, type, priority, and the workspaces, workflow and agents
it needs. There are two ways:

- **Rewrite** (the default): the **Writer** reads the code and writes the task.
- **Goal:** the **Analyst** first asks you about the goal, round by round, and your answers come
  through Needs you. It uses the
  [grill-with-docs](https://skills.sh/mattpocock/skills/grill-with-docs) skill when its CLI has
  it, and works by the same method when it doesn't.

A written task starts by itself when there is room, unless it has a question, comes from outside, or
you asked to review new tasks (see [Approval gates](#approval-gates)).

Until a task starts, **Rewrite** (`Shift+W` on the task) hands it back to either
of them, with a note on what to change if you like. Your first words are kept, workspaces you
picked stay, and a Ready task goes back to Backlog while it is rewritten. A source that syncs
later never overwrites a written task.

## How stages start and hand over

Once a task starts, nothing else needs a click, except the approvals its autonomy level and its workflow have:

1. The first stage starts with the role the workflow gives it. In most built-in workflows that is
   the **Lead**; PR Review starts with the Reviewer, and the Economy ones mostly with the
   Developer.
2. Each stage's agent gets its job typed into its session: its own rules, the stage's
   instructions and success criteria, what this stage receives (see
   [What a stage receives](#what-a-stage-receives)), how to work with the other agents (see
   [Who may ask whom](#who-may-ask-whom)), and what to pass on and how to finish.
3. `tako stage done` passes its summary and named fields on, and Tako starts the next stage's
   agent.

A role nobody picked is filled by the project's default agent for it, then by your active agents
with that role, then by the built-in one. If an agent goes quiet before it finished, Tako reminds
it twice, then asks you in Needs you. A session that ends mid-stage starts again with the same
job, up to three times, and then the stage fails and follows the workflow. If a CLI waits at a
sign-in or trust screen, Tako asks you to look. A stage with no time limit of its own stops after
`automation.stage_timeout_minutes` (two hours).

## Worktrees

Each task gets one worktree per workspace, `~/.tako/wt/KEY/<ws>`, on the task branch. Every
agent on that workspace's track works there, one stage at a time, so the next stage sees the
previous one's commits. Delivery merges the task branch; there are no per-agent branches.

## Approval gates

| Gate | Where you decide | Manual or automated | Where to set it |
| --- | --- | --- | --- |
| Task review | Needs you: start it, have it rewritten, cancel it | At every step; at the other levels only tasks from outside wait, unless their source is set to auto approve | Settings › Automation, Projects › Sources |
| Plan | Needs you: build it, or say what to change | At every step | Settings › Automation, or the task |
| Questions about a goal | Needs you: answer the Analyst | Manual, in Goal mode only | New task, or Rewrite |
| Open questions | Needs you: edit the setup, then start it | Manual | The Writer's confidence and questions |
| Agent permission prompts | Needs you: allow or deny | Manual | The agent CLI's own permission settings |
| Human Approval stage (or any stage set to manual) | Needs you: approve, request changes, reject; the Run tab: `a` approves, `x` rejects; `tako stage approve\|reject KEY` | Manual | The workflow |
| Merge | Needs you: merge, or say what to change | Before merge (the default) and at every step | Settings › Automation, or the task |
| Check | none | Automated, on a trial merge before you are asked. A clash or a failed check goes back to the developer, up to twice | The workspace's Check field, or found in the repo |
| Health check, deploy, release tag | none | Automated when set, blocks on failure | Projects › Delivery, or the workspace card |

The check runs the task branch's own code (its tests and build scripts) as you, outside the agent
CLI's own permission rules, before you approve the merge. For work you don't trust, set the
workspace's check command to one that runs in a sandbox, or to `none`.

Anything that stops a task, whatever it is, becomes one **Problem** in Needs you, with what you can
do about it: try again, send it back with a note, give it to another agent, or cancel the task.

A Human Approval stage asks you in Needs you as soon as its track reaches it; no agent runs it.
Approving passes the stage with your note as its summary and the track goes on. Requesting
changes or rejecting fails it: the workflow retries it, follows its edge on fail (for example back
to Build) or blocks the task. An optional one (as in PR Review) can also be skipped with `>`.

Your yes to a merge is for the commits the question names. If an agent commits after it was asked,
Tako merges nothing and asks you again about the newer commits.

For a hands-off flow: a source set to auto approve, a workflow without Human Approval stages, and
**Merge without my approval** on. For full supervision: manual tasks with that switch off.

## Workflows in depth

### Three graphs, one per profile

A workflow holds up to three graphs, and the task's **profile** picks one:

| Profile | For | What it changes |
| --- | --- | --- |
| **Economy** | Small or cheap work | Fewer agents and one more try after a failure |
| **Balanced** | Most work, and the default | Each role does its part, with two more tries |
| **Performance** | Hard or risky work | More checks, three more tries, and a Reviewer who may ask anyone on the task |

A profile without its own graph uses the Balanced one. The profile also picks the model: every agent
has a model, and an Economy and a Performance one if you set them (**Agents**, Model and CLI).

Set the profile on a new task or on the task's page. Without one, a task uses its project's, then
the global one (**Settings › Automation**, Profile for new tasks). A run keeps the profile, the
workflow version and the models it started with.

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

A failed check goes back to Build, or to a Fix stage that returns to the check, as often as the
profile allows; then the task asks you (a Problem). PR Review is different: what is wrong with
the pull request goes into the feedback and fails nothing.

When a new version of Tako draws a built-in workflow anew, new tasks use the new drawing. Your copies
and the tasks already running keep theirs.

### Stages, groups and edges

- **Stage:** one step with a type (Analyze, Plan, Build, Test, Review, Validate, Fix, Human
  Approval... or [your own](#roles-and-stage-types-of-your-own)), a role, instructions, what makes it
  done, retries, a timeout and what it passes on. An optional stage can be skipped, by you or when
  it fails.
- <a id="groups"></a>**Group:** stages one agent does in order, in one session. Nothing is handed
  over inside it; before each next stage the agent gets a short **Continue** note. A group has one
  role and moves on when its last stage is done. Work sent back to a group starts at its first stage.
- **Edge:** where the work goes next, and what the next stage receives.

| Edge | What it does |
| --- | --- |
| Hand-off | Gives the work to the next stage |
| Collaborate | The same, and both agents may ask each other while the task is open |
| Continue | The next stage inside a group |

Every edge is taken **on pass**, **on fail** or on a **named result** (`tako stage done "..."
--result needs_fix`), and can have a maximum of tries. When the tries are used up and nothing else
fits, the task asks you (a Problem).

A Validate stage that ends a workflow waits until every workspace of the task has got that far, so
it checks the change as a whole.

### The editor

![A workflow in the editor](screenshots/settings-workflows.png)

**Settings › Workflows** lists the workflows, then the roles and stage types they may name. Enter
opens a workflow. Built-in ones are read only: `d` makes a global copy and `D` a copy for the current
project.

- **The tabs** are the three profiles. `=` makes a profile the same as Balanced, or gives it its own
  graph to change.
- **The graph** is where you add stages (`n`) and edges (`e`), group stages (Space marks them, `g`
  groups, `G` ungroups) and delete (`x`). The palette under it does the same with the mouse.
- **The panel beside the palette** holds what you selected: a stage, a group or an edge with its
  template.
- **Dry run** (`t`) walks the graph of the profile on show, once with every stage passing and once
  with a failure.
- **Publish** (Ctrl+Enter) makes your draft the next version. Tako refuses a workflow that can't run
  and takes you to the first problem: a stage nothing leads to, an edge without a template, a role
  that doesn't exist.

Every change is saved as a draft at once. New runs use the newest published version; running tasks
keep theirs. Every key is in [Using Tako › Workflows](using-tako.md#workflows).

A workflow you made before Tako had profiles opens as a Balanced graph, with the other two the same
as it. Nothing about it changes until you publish.

### What a stage receives

A stage gets what the template of the edge into it says, and nothing else about the task or the
other stages. Each edge has its own template, and it can't be empty.

**What a stage passes on.** Every stage passes on its summary, plus named fields. Set them in the
stage's **Passes on** setting as `key: what to write`, separated with `;`, with `!` after the key
of one the stage can't pass without:

```text
how_to_test!: How to check it; risks: What to watch
```

The agent is told which fields there are and fills them in:
`tako stage done "Added the export" --pass how_to_test="cargo test export"`. Until you change
them, Analyze passes on files and must_not_break, Plan steps and tests, Generate Tests tests,
Build and Fix changes and how_to_test, Test checked, and Review notes, none of them required.

**Tako's own template.** A new edge starts with it, and it follows when you change what the stage
before passes on. It is short on purpose:

| Stage | Receives |
| --- | --- |
| The first one | The whole task and its other workspaces |
| Every later one | Title, goal, acceptance criteria and pinned notes, and what the stage before passed on, or why it failed |
| Review | Also the branch to read |
| Validate | Also the definition of done and the other workspaces |
| Human Approval | No task fields, only what the stages passed on |
| The next one in a group | Only the Continue note: it is the same session |

A stage that is retried gets the same again and why it failed. Some stages of the built-in workflows
also hear from an earlier one, such as Build from Analyze and Plan. Anything else an agent needs, it
asks for.

**Your own words.** Select the edge, go to its template and press Enter. Typing `{{` lists the
placeholders that fit, the arrows pick one and Tab completes it. `p` shows it as the agent will
read it, with sample values, and `r` brings Tako's own text back.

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

A paragraph whose placeholders are all empty is left out with its heading, so one template can
cover a stage that sometimes has nothing to say. After a group, `{{prev.summary}}` has a line for
each of its stages.

The Run tab shows what each stage **Received**, word for word.

The Launch prompt template no longer holds the task. If you made your own Launch template with
`{{task.brief}}` in it, every stage still gets the whole task until you take that out.

### Who may ask whom

The workflow decides who an agent may message on its own (`tako ask`, `tako send`). The first rule
that fits wins:

1. Only agents on the same task, never another task's.
2. **A reply is always allowed**, and whoever is asked must answer.
3. An **Open stage** may ask anyone on the task, in every workspace. Its question comes in the
   stage's own template, so the other agent sees who asks and why.
4. Stages joined by a **Collaborate** edge may ask each other.
5. The Leads of a task's workspaces may ask each other.
6. Anyone may ask the Lead of their own workspace.

Everything else is refused, and the agent is told who it may ask instead. `tako who` lists everyone
on the task, marked `can ask` or `reply only`.

Every stage's prompt also holds the **Agent Collaboration** template (Settings › Prompt templates),
which tells the agent how to work with the others:

- Nothing waits: the question is typed into the other agent's session at its next idle prompt,
  and the answer comes back the same way. `tako reply m12 "..."` goes on for as many rounds as it
  takes.
- Each agent keeps its own stage and context. An answer is the fact asked for, never a
  conversation's history.
- A message never starts, passes or fails a stage. Only `tako stage done` and `tako stage fail`
  move the workflow.

An agent whose stage is done keeps its session until the task is delivered, so it can still
answer. Write your own template of this kind and make it active to change how your agents talk;
`template.collaboration` picks one per project or per agent.

### Roles and stage types of your own

Below the workflows, `n` makes a new role or stage type, `d` a copy, Enter changes one of yours and
`x` archives it. The built-in ones are read only.

- **A role** has a name and a description. Give it to an agent (**Agents**) and to the stages it
  should run.
- **A stage type** has what an agent on such a stage is told to do, and the fields it passes on. A
  stage takes the fields when you give it the type; later changes to the type's fields don't reach
  stages you already have.

One that an agent, an assignment or a workflow still names can't be archived.

### How a task picks its workflow

Each workspace of a task picks its workflow on its own; the first match wins:

1. The task's own choice (the Inbox setup sheet)
2. The task's source
3. The project's choice for that workspace
4. The workspace
5. The project
6. The task type's default
7. Generic

**Settings › Task types** shows, for each type, the workflow it uses at every level.

## Known limitations

Tako is pre-release. These are the gaps you are most likely to meet:

- Merges are always merge commits and task branches follow Tako's own naming; there is no
  setting for the merge strategy, branch names or required CI checks yet.
- Labels and workspaces can't be edited by hand after a task is written; Rewrite can change its
  workspaces.
- Tako reads each agent CLI's prompt from its terminal. A CLI update that changes its input box can
  hold a job back; Needs you says so, and **Settings › Agent CLIs** has the patterns.
- Signed installers for macOS and Windows, the system tray and VoiceOver support are still to come.
