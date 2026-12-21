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
    Inbox --> Backlog: you defer it, or intake has questions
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
```

| Column | What it means | Who moves it on |
| --- | --- | --- |
| Inbox | New, waiting for your review of intake's proposal | You |
| Backlog | Parked, or intake needs an answer only you have | You |
| Ready | Approved and queued; starts when there is room | Tako |
| In Progress | Stages are running on one or more tracks | Agents and Tako |
| Awaiting Approval | Every track is done; the merge waits for you | You |
| Blocked | A stage or delivery failed and needs a decision | You |
| Done | Merged, verified and delivered | Tako |
| Archived | Rejected, cancelled, a duplicate, or old done work (kept for a week) | |

## Worktrees

Each task gets one worktree per workspace, `~/.tako/wt/KEY/<ws>`, on the task branch. Every
agent on that workspace's track works there, one stage at a time, so the next stage sees the
previous one's commits. Delivery merges the task branch; there are no per-agent branches.

## Approval gates

| Gate | Where you decide | Manual or automated | Where to set it |
| --- | --- | --- | --- |
| Intake review | Inbox: approve, backlog, reject, duplicate | Manual for manual tasks; automated for a source set to auto approve | The source, in Settings › Sources |
| Intake questions | Inbox or Backlog: edit the setup, then approve | Manual | Intake's confidence and questions |
| Agent permission prompts | Needs you: allow or deny | Manual | The agent's Permissions tab |
| Human Approval stage (or any stage set to manual) | Needs you: approve, request changes, reject; the Runs tab: `a` approves, `Shift+X` rejects; `tako stage approve\|reject KEY` | Manual | The workflow |
| Merge approval | Needs you: approve, request changes, reject | Manual by default; automated with **Merge without my approval** | Settings › Automation |
| Verification | none | Automated, blocks on failure | The workspace's Verify field |
| Health check, deploy, release tag | none | Automated when set, blocks on failure | Settings › Delivery, or the workspace card |

A Human Approval stage asks you in Needs you as soon as its track reaches it; no agent runs it.
Approving passes the stage with your note as its summary and the track goes on. Requesting
changes or rejecting fails it: the workflow retries it, follows its fail path (for example back to
Build) or blocks the task. An optional one (as in PR Review) can also be skipped with `x`.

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
  what happens on failure. `a` adds a stage, `c` copies, `x` deletes, `Alt+↑` `Alt+↓` move it.
- **Graph view** (Ctrl+Shift+G, Cmd+Shift+G on a Mac): one box per stage or group of stages that
  run together. `g` runs a box together with the next, `e` adds a branch (on pass, on fail or on a
  named result), `−` `+` change a loop's limit, and `a` adds an approval gate after the box.
- **Dry run** (`t`): the path a sample task takes when every stage passes, and when the first
  stage that can fail fails once.
- **Publish** (Ctrl+Enter): edits stay a draft until you publish them as the next version. New
  runs use the newest version; running tasks keep theirs.

Every key is in [Using Tako › Workflows](using-tako.md#workflows).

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

- **A workspace with no agents never starts its track,** and nothing says so. Check the agents in
  the Inbox setup sheet (`e`) before you approve.
- Merges are always merge commits and task branches follow Tako's own naming; there is no
  setting for the merge strategy, branch names or required CI checks yet.
- The New task form is still the older one, and labels and workspaces can't be changed after
  intake.
- Signed macOS bundles, the system tray and VoiceOver support are still to come.
