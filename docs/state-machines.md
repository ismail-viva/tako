# State machines

Generated from `crates/tako-core/src/machine/` by the `docs_match_the_tables` test (`TAKO_BLESS=1 cargo nextest run -p tako-core` rewrites this file). Statuses change only through these tables. Guards are in brackets. Edges marked "inferred" are not stated in the data model and wait for confirmation (PROGRESS.md, Open questions).

## Task

```mermaid
stateDiagram-v2
    [*] --> backlog: you type a goal
    backlog --> clarifying: unclear or risky, clarification approval
    backlog --> todo: intake done, joins the queue
    clarifying --> backlog: you answer, intake goes on (inferred)
    todo --> planned: slot free, planner splits and assigns [dependencies done]
    planned --> in_progress: sessions start, after plan approval if on
    in_progress --> testing: every implement item done
    testing --> in_review: tests pass, reviewers check
    testing --> in_progress: a check failed, fix items created [iteration under the limit]
    testing --> blocked: a check failed after max_qa_iterations [iteration at the limit]
    in_review --> in_progress: a check failed, fix items created [iteration under the limit]
    in_review --> blocked: a check failed after max_qa_iterations [iteration at the limit]
    in_review --> awaiting_approval: lead submits the review summary [required checks passed]
    in_review --> merging: auto_merge on, skips your approval [required checks passed]
    awaiting_approval --> merging: you approve
    awaiting_approval --> in_progress: you request changes
    awaiting_approval --> cancelled: you reject
    merging --> done: branches merged, final verification passed
    blocked --> in_progress: you answer the blocker (inferred)
    done --> archived: you archive the task (inferred)
    cancelled --> archived: you archive the task (inferred)
    archived --> [*]
```

| From | Event | Guard | To | Basis |
| --- | --- | --- | --- | --- |
| backlog | clarify | - | clarifying | doc |
| backlog | queue | - | todo | doc |
| clarifying | clarification_answered | - | backlog | inferred |
| todo | plan | dependencies done | planned | doc |
| planned | start | - | in_progress | doc |
| in_progress | implement_done | - | testing | doc |
| testing | tests_passed | - | in_review | doc |
| testing | check_failed | iteration under the limit | in_progress | doc |
| testing | check_failed | iteration at the limit | blocked | doc |
| in_review | check_failed | iteration under the limit | in_progress | doc |
| in_review | check_failed | iteration at the limit | blocked | doc |
| in_review | submit_for_approval | required checks passed | awaiting_approval | doc |
| in_review | auto_merge | required checks passed | merging | doc |
| awaiting_approval | approve | - | merging | doc |
| awaiting_approval | request_changes | - | in_progress | doc |
| awaiting_approval | reject | - | cancelled | doc |
| merging | merged | - | done | doc |
| blocked | unblock | - | in_progress | inferred |
| done | archive | - | archived | inferred |
| cancelled | archive | - | archived | inferred |

## Work item

```mermaid
stateDiagram-v2
    [*] --> todo: planner or lead adds it
    todo --> in_progress: tako work start [dependencies done]
    in_progress --> done: tako work done
    in_progress --> failed: tako work fail, or its session failed
    failed --> todo: retried [retries under the limit]
    failed --> todo: reassigned to another agent [retries at the limit]
    in_progress --> blocked: agent is blocked (inferred)
    blocked --> in_progress: blocker answered (inferred)
    todo --> cancelled: lead removes it or the task is cancelled (inferred)
    in_progress --> cancelled: lead removes it or the task is cancelled (inferred)
    blocked --> cancelled: lead removes it or the task is cancelled (inferred)
    failed --> cancelled: lead removes it or the task is cancelled (inferred)
    done --> [*]
    cancelled --> [*]
```

| From | Event | Guard | To | Basis |
| --- | --- | --- | --- | --- |
| todo | start | dependencies done | in_progress | doc |
| in_progress | done | - | done | doc |
| in_progress | fail | - | failed | doc |
| failed | retry | retries under the limit | todo | doc |
| failed | reassign | retries at the limit | todo | doc |
| in_progress | block | - | blocked | inferred |
| blocked | unblock | - | in_progress | inferred |
| todo | cancel | - | cancelled | inferred |
| in_progress | cancel | - | cancelled | inferred |
| blocked | cancel | - | cancelled | inferred |
| failed | cancel | - | cancelled | inferred |

## Agent session

```mermaid
stateDiagram-v2
    [*] --> starting: task starts with the agent assigned
    starting --> running: launch_cmd or resume_cmd runs
    running --> idle: idle_pattern matches
    idle --> running: input or queued messages
    running --> waiting_approval: permission_pattern matches
    waiting_approval --> running: you answer the approval
    running --> completed: tako done or approval submitted
    idle --> completed: tako done or approval submitted
    running --> stopped: you stop it, or it exits
    idle --> stopped: you stop it, or it exits
    running --> failed: crash or launch error
    running --> interrupted: reboot or daemon shutdown
    idle --> interrupted: reboot or daemon shutdown
    waiting_approval --> interrupted: reboot or daemon shutdown
    interrupted --> starting: daemon starts again, no attach needed
    stopped --> starting: you attach
    completed --> starting: you attach
    failed --> starting: you attach
    running --> closed: conversation cleared or new session, opens the next tab
    idle --> closed: conversation cleared or new session, opens the next tab
    stopped --> closed: you unassign the agent or archive the task
    completed --> closed: you archive the task
    closed --> [*]
```

| From | Event | Guard | To | Basis |
| --- | --- | --- | --- | --- |
| starting | launched | - | running | doc |
| running | idle_matched | - | idle | doc |
| idle | input | - | running | doc |
| running | permission_matched | - | waiting_approval | doc |
| waiting_approval | approval_answered | - | running | doc |
| running | submitted | - | completed | doc |
| idle | submitted | - | completed | doc |
| running | stop | - | stopped | doc |
| idle | stop | - | stopped | doc |
| running | crash | - | failed | doc |
| running | interrupt | - | interrupted | doc |
| idle | interrupt | - | interrupted | doc |
| waiting_approval | interrupt | - | interrupted | doc |
| interrupted | daemon_start | - | starting | doc |
| stopped | attach | - | starting | doc |
| completed | attach | - | starting | doc |
| failed | attach | - | starting | doc |
| running | clear | - | closed | doc |
| idle | clear | - | closed | doc |
| stopped | unassign | - | closed | doc |
| stopped | archive_task | - | closed | doc |
| completed | archive_task | - | closed | doc |
