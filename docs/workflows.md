# Workflows, lifecycle and approval gates

How a task moves through Tako, where it waits for you, and how to shape the workflows it runs. The [getting started guide](getting-started.md) walks one task through all of it.

## The task lifecycle

Every task sits in one of eight columns on the Tasks board. Workflow stages show on the card (one
chip per workspace) and never become columns of their own.

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Inbox: created (manual or a source)
    Inbox --> Ready: you approve
    Inbox --> Backlog: you defer it, or it has open questions
    Backlog --> Ready: you approve
    Ready --> InProgress: the first stage starts
    InProgress --> AwaitingApproval: every track done
    AwaitingApproval --> InProgress: you request changes
    AwaitingApproval --> Done: approved, merged, verified, delivered
    InProgress --> Blocked: a stage fails for good
    AwaitingApproval --> Blocked: delivery fails
    Blocked --> InProgress: you resume or retry
    Inbox --> Archived: rejected or a duplicate
    Done --> Archived
    Archived --> Backlog: you un-archive
    Archived --> Done: you un-archive finished work
```

| Column | What it means | Who moves it on |
| --- | --- | --- |
| Inbox | Being written, or written and waiting for your review | You |
| Backlog | Parked, or it has a question only you can answer | You |
| Ready | Approved and queued; starts when there is room | Tako |
| In Progress | Stages are running on one or more tracks | Agents and Tako |
| Awaiting Approval | Every track is done; the merge waits for you | You |
| Blocked | A stage or delivery failed and needs a decision | You |
| Done | Merged, verified and delivered | Tako |
| Archived | Rejected, cancelled, a duplicate, or old done work (hidden by default; the board keeps a week) | You |

## Writing a task

You type a line or a page; an agent turns it into a complete task: title, description, goals,
acceptance criteria, definition of done, type, priority, and the workspaces, workflow and agents
it needs. There are two ways:

- **Rewrite** (the default): the **Writer** reads the code and writes the task.
- **Goal:** the **Analyst** first asks you about the goal, round by round, and your answers come
  through Needs you. It uses the
  [grill-with-docs](https://skills.sh/mattpocock/skills/grill-with-docs) skill when its CLI has
  it, and works by the same method when it doesn't.

Until a task starts, **Rewrite** (`Shift+W` in the Inbox or on the task) hands it back to either
of them, with a note on what to change if you like. Your first words are kept, workspaces you
picked stay, and a Ready task goes back to Backlog until you approve it again. A source that syncs
later never overwrites a written task.

## How stages start and hand over

Approve a task and nothing else needs a click, except the approvals the workflow itself has:

1. The **Lead** goes first in every built-in workflow (PR Review starts with the Reviewer). In
   your own workflows, the first stage goes to the role you gave it.
2. Each stage's agent gets its job typed into its session: its own rules, the stage's
   instructions and success criteria, what this stage receives (see
   [Handoffs](#handoffs)), how to work with the other agents (see
   [Agent collaboration](#agent-collaboration)), and what to pass on and how to finish.
3. `tako stage done` passes its summary and named fields on, and Tako starts the next stage's
   agent.

A role nobody picked is filled by the project's default agent for it, then by your active agents
with that role, then by the built-in one. If an agent goes quiet before it finished, Tako reminds
it twice, then asks you in Needs you. A session that ends mid-stage starts again with the same
job, up to three times, and then the stage fails and follows the workflow. If a CLI waits at a
sign-in or trust screen, Tako asks you to look.

## Worktrees

Each task gets one worktree per workspace, `~/.tako/wt/KEY/<ws>`, on the task branch. Every
agent on that workspace's track works there, one stage at a time, so the next stage sees the
previous one's commits. Delivery merges the task branch; there are no per-agent branches.

## Approval gates

| Gate | Where you decide | Manual or automated | Where to set it |
| --- | --- | --- | --- |
| Task review | Inbox: approve, backlog, reject, duplicate, or have it rewritten | Manual; automated for a source set to auto approve, the manual one included | Projects › Sources |
| Questions about a goal | Needs you: answer the Analyst | Manual, in Goal mode only | New task, or Rewrite |
| Open questions | Inbox or Backlog: edit the setup, then approve | Manual | The Writer's confidence and questions |
| Agent permission prompts | Needs you: allow or deny | Manual | The agent CLI's own permission settings |
| Human Approval stage (or any stage set to manual) | Needs you: approve, request changes, reject; the Run tab: `a` approves, `Shift+X` rejects; `tako stage approve\|reject KEY` | Manual | The workflow |
| Merge approval | Needs you: approve, request changes, reject | Manual by default; automated with **Merge without my approval** | Settings › Automation, or Projects › Delivery |
| Verification | none | Automated, blocks on failure | The workspace's Verify field |
| Health check, deploy, release tag | none | Automated when set, blocks on failure | Projects › Delivery, or the workspace card |

A Human Approval stage asks you in Needs you as soon as its track reaches it; no agent runs it.
Approving passes the stage with your note as its summary and the track goes on. Requesting
changes or rejecting fails it: the workflow retries it, follows its fail path (for example back to
Build) or blocks the task. An optional one (as in PR Review) can also be skipped with `x`.

Your yes to a merge is for the commits the question names. If an agent commits after it was asked,
Tako merges nothing and asks you again about the newer commits.

For a hands-off flow: a source set to auto approve, a workflow without Human Approval stages, and
**Merge without my approval** on. For full supervision: manual tasks with that switch off.

## Workflows in depth

### Built-in workflows

| Workflow | Stages | Default for |
| --- | --- | --- |
| Standard Development | Analyze → Plan → Build → Test → Review → Validate | Feature |
| TDD | Analyze → Generate Tests → Build → Test → Fix (optional) → Review | Test |
| Bug Fix | Analyze Bug → Reproduce → Generate Regression Test → Fix → Test → Review (optional) | Bug Fix |
| Debug | Analyze → Reproduce → Investigate → Fix → Validate | Debug |
| Refactoring | Analyze → Plan → Build → Test → Review | Refactor |
| PR Review | Analyze Changes → Review Code → Run Checks (optional) → Generate Feedback → Human Approval (optional) | Code Review |
| Quick Task | Analyze → Build → Test (optional) → Validate | Hotfix, Documentation, Chore, Research |
| Generic | Analyze → Build → Test → Validate | Anything else |

### The builder

In **Settings › Workflows**, templates are read only: `u` makes a global copy and `U` a copy for
the current project.

- **List view:** stages as cards, and the selected stage's settings: name, type, agent role,
  whether it starts by itself, optional, instructions, success criteria, retry limit, timeout and
  what happens on failure and what it passes on. `a` adds a stage, `c` copies, `x` deletes, `Alt+↑` `Alt+↓` move it.
- **Graph view** (Ctrl+Shift+G, Cmd+Shift+G on a Mac): one box per stage or group of stages that
  run together. `g` runs a box together with the next, `e` adds a branch (on pass, on fail or on a
  named result), `−` `+` change a loop's limit, and `a` adds an approval gate after the box.
- **Handoffs** (Ctrl+Shift+H, Cmd+Shift+H on a Mac): what each stage receives from the one before
  it. See [Handoffs](#handoffs).
- **Dry run** (`t`): the path a sample task takes when every stage passes, and when the first
  stage that can fail fails once.
- **Publish** (Ctrl+Enter): edits stay a draft until you publish them as the next version. New
  runs use the newest version; running tasks keep theirs.

Every key is in [Using Tako › Workflows](using-tako.md#workflows).

### Handoffs

A handoff is what a stage receives when it starts. Every way into a stage has its own: Build →
Test on pass, Test → Build on fail, and the start of the workflow into its first stage. The stage
gets what that handoff's template shows, and nothing else about the task or the other stages.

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

**What the next stage receives.** Open a workflow and pick **Handoffs** (Ctrl+Shift+H). Pick a
handoff, then choose its template (`p` goes to the next one, or click it):

| Template | The stage receives |
| --- | --- |
| Agent Collaboration (the default) | The goal, the criteria and what the agent before chose to pass on. It asks the other agents for anything else (see [Agent collaboration](#agent-collaboration)) |
| Whole task | Every field of the task, and what the agent before passed on |
| Summary only | Only what the agent before passed on |

To go further, switch single pieces of context on or off, or press `e` and write the text
yourself: typing `{{` lists the placeholders that fit, the arrows pick one and Tab completes it.
The preview shows the result with sample values. A built-in workflow is read only, so your first
change makes your own copy of it and is made there. Templates are part of the workflow: they stay
a draft until you publish (Ctrl+Enter), and running tasks keep theirs. Tasks use your copy once a
task type, a project or a workspace names it (see
[How a task picks its workflow](#how-a-task-picks-its-workflow)).

| Placeholder | What it stands for |
| --- | --- |
| `{{task.title}}`, `{{task.goal}}`, `{{task.acceptance_criteria}}`... | One field of the task: key, title, type, priority, description, goal, scope, acceptance_criteria, definition_of_done, risks, pinned_notes |
| `{{task.ask}}` | The goals, or the description when there are none |
| `{{task.brief}}` | The whole task |
| `{{from.summary}}`, `{{from.how_to_test}}`... | What the stage before said: name, agent, summary, failure, artifacts, result, and each field it passes on |
| `{{stages.plan.summary}}`... | The same for any stage, by its key |
| `{{stage.name}}`, `{{stage.attempt}}`, `{{stage.last_failure}}` | This stage, and why it failed last time |
| `{{workflow.stages}}`, `{{workflow.others}}` | Every stage and how it stands; the task's other workspaces |
| `{{workspace.name}}`, `path`, `branch`, `base`; `{{project.name}}` | Where the work is |

A paragraph whose placeholders are all empty is left out with its heading, so one template can
cover a stage that sometimes has nothing to say. A stage that runs together with others in a group
hands over with them: `{{from.summary}}` then has a line for each.

**Agent Collaboration**, the default, is short on purpose: the agent
that finishes a stage decides what the next one needs and writes it in its summary and fields.

| Stage | Receives |
| --- | --- |
| The first one | The whole task and its other workspaces |
| Every later one | Title, goal, acceptance criteria and pinned notes |
| Review | Also the branch to read |
| Validate | Also the definition of done and the other workspaces |
| Human Approval | No task fields, only what the stages passed on |

Every later stage also gets what the stage before it passed on (or why it failed), and what the
stages named in its **inputs** passed on: in the built-in workflows Build names Analyze and Plan.
A stage that is retried gets the same handoff again and why it failed. Anything else an agent
needs, it asks for.

The Run tab shows what each stage **Received**, word for word.

The Launch prompt template no longer holds the task. If you made your own Launch template with
`{{task.brief}}` in it, every stage still gets the whole task until you take that out.

### Agent collaboration

Every stage's prompt, in every workflow, holds the **Agent Collaboration** template (Settings ›
Prompt templates). It tells the agent how to work with the others:

- Either agent can start: `tako ask <handle> "question"` or `tako send`, to the agent who had the
  work before (`{{team.previous}}`), `@lead`, or anyone `tako who` lists.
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
