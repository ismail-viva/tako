# State machines

Generated from `crates/tako-core/src/machine/` by the `docs_match_the_tables` test (`TAKO_BLESS=1 cargo nextest run -p tako-core` rewrites this file). Statuses change only through these tables. Guards are in brackets. Edges marked "(added)" are not in the data model; Ismail agreed them on 2026-12-13 (PROGRESS.md, Decisions). The task lifecycle (8 board states) comes from the multi-workspace plan (2026-12-19); its "(added)" edges keep every state reachable, and unblocking returns to `task.blocked_from_state`. The legacy task status stays read-only until the workflow engine replaces it.

## Task lifecycle

```mermaid
stateDiagram-v2
    [*] --> inbox: imported, captured or created
    inbox --> backlog: intake needs review or an answer
    inbox --> ready: you approve, or a source rule does
    backlog --> ready: you approve, or a source rule does
    backlog --> inbox: you run intake again (added)
    ready --> backlog: you take it off Ready (added)
    ready --> in_progress: scheduler starts the first workspace track [dependencies done]
    in_progress --> awaiting_approval: approval stage or delivery gate
    in_progress --> done: delivery requirements met
    awaiting_approval --> in_progress: you approve, delivery goes on
    awaiting_approval --> in_progress: you request changes, new run
    awaiting_approval --> done: approved at the last gate
    ready --> blocked: dependency stuck
    in_progress --> blocked: failure, stuck dependency or permission
    awaiting_approval --> blocked: delivery failed
    blocked --> ready: unblocked, back to ready (added)
    blocked --> in_progress: unblocked, back to in progress (added)
    blocked --> awaiting_approval: unblocked, back to awaiting approval (added)
    inbox --> archived: you reject
    backlog --> archived: you reject
    awaiting_approval --> archived: you reject
    ready --> archived: you cancel
    in_progress --> archived: you cancel
    awaiting_approval --> archived: you cancel
    blocked --> archived: you cancel
    inbox --> archived: you archive
    backlog --> archived: you archive
    ready --> archived: you archive
    done --> archived: you archive
    archived --> [*]
```

| From | Event | Guard | To | Basis |
| --- | --- | --- | --- | --- |
| inbox | triage | - | backlog | doc |
| inbox | approve | - | ready | doc |
| backlog | approve | - | ready | doc |
| backlog | reprocess | - | inbox | added |
| ready | defer | - | backlog | added |
| ready | start | dependencies done | in_progress | doc |
| in_progress | request_approval | - | awaiting_approval | doc |
| in_progress | complete | - | done | doc |
| awaiting_approval | approve | - | in_progress | doc |
| awaiting_approval | request_changes | - | in_progress | doc |
| awaiting_approval | complete | - | done | doc |
| ready | block | - | blocked | doc |
| in_progress | block | - | blocked | doc |
| awaiting_approval | block | - | blocked | doc |
| blocked | unblock_ready | - | ready | added |
| blocked | unblock_in_progress | - | in_progress | added |
| blocked | unblock_approval | - | awaiting_approval | added |
| inbox | reject | - | archived | doc |
| backlog | reject | - | archived | doc |
| awaiting_approval | reject | - | archived | doc |
| ready | cancel | - | archived | doc |
| in_progress | cancel | - | archived | doc |
| awaiting_approval | cancel | - | archived | doc |
| blocked | cancel | - | archived | doc |
| inbox | archive | - | archived | doc |
| backlog | archive | - | archived | doc |
| ready | archive | - | archived | doc |
| done | archive | - | archived | doc |

## Task (legacy status)

```mermaid
stateDiagram-v2
    [*] --> backlog: you type a goal
    backlog --> clarifying: unclear or risky, clarification approval
    backlog --> todo: intake done, joins the queue
    clarifying --> backlog: you answer, intake goes on (added)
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
    merging --> blocked: merge or final verification failed (added)
    blocked --> in_progress: you answer the blocker (added)
    done --> archived: you archive the task (added)
    cancelled --> archived: you archive the task (added)
    backlog --> cancelled: you cancel the task (added)
    clarifying --> cancelled: you cancel the task (added)
    todo --> cancelled: you cancel the task (added)
    planned --> cancelled: you cancel the task (added)
    in_progress --> cancelled: you cancel the task (added)
    testing --> cancelled: you cancel the task (added)
    in_review --> cancelled: you cancel the task (added)
    awaiting_approval --> cancelled: you cancel the task (added)
    merging --> cancelled: you cancel the task (added)
    blocked --> cancelled: you cancel the task (added)
    archived --> [*]
```

| From | Event | Guard | To | Basis |
| --- | --- | --- | --- | --- |
| backlog | clarify | - | clarifying | doc |
| backlog | queue | - | todo | doc |
| clarifying | clarification_answered | - | backlog | added |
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
| merging | merge_failed | - | blocked | added |
| blocked | unblock | - | in_progress | added |
| done | archive | - | archived | added |
| cancelled | archive | - | archived | added |
| backlog | cancel | - | cancelled | added |
| clarifying | cancel | - | cancelled | added |
| todo | cancel | - | cancelled | added |
| planned | cancel | - | cancelled | added |
| in_progress | cancel | - | cancelled | added |
| testing | cancel | - | cancelled | added |
| in_review | cancel | - | cancelled | added |
| awaiting_approval | cancel | - | cancelled | added |
| merging | cancel | - | cancelled | added |
| blocked | cancel | - | cancelled | added |

## Work item

```mermaid
stateDiagram-v2
    [*] --> todo: planner or lead adds it
    todo --> in_progress: tako work start [dependencies done]
    in_progress --> done: tako work done
    in_progress --> failed: tako work fail, or its session failed
    failed --> todo: retried [retries under the limit]
    failed --> todo: reassigned to another agent [retries at the limit]
    in_progress --> blocked: agent is blocked (added)
    blocked --> in_progress: blocker answered (added)
    todo --> cancelled: lead removes it or the task is cancelled (added)
    in_progress --> cancelled: lead removes it or the task is cancelled (added)
    blocked --> cancelled: lead removes it or the task is cancelled (added)
    failed --> cancelled: lead removes it or the task is cancelled (added)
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
| in_progress | block | - | blocked | added |
| blocked | unblock | - | in_progress | added |
| todo | cancel | - | cancelled | added |
| in_progress | cancel | - | cancelled | added |
| blocked | cancel | - | cancelled | added |
| failed | cancel | - | cancelled | added |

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
    starting --> failed: launch error (added)
    starting --> interrupted: reboot or daemon shutdown (added)
    idle --> failed: no heartbeat and no process (added)
    waiting_approval --> failed: crash, or no heartbeat and no process (added)
    waiting_approval --> stopped: you stop it, or it exits (added)
    failed --> closed: you unassign the agent or archive the task (added)
    interrupted --> closed: you unassign the agent or archive the task (added)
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
| starting | crash | - | failed | added |
| starting | interrupt | - | interrupted | added |
| idle | crash | - | failed | added |
| waiting_approval | crash | - | failed | added |
| waiting_approval | stop | - | stopped | added |
| failed | unassign | - | closed | added |
| failed | archive_task | - | closed | added |
| interrupted | unassign | - | closed | added |
| interrupted | archive_task | - | closed | added |

## Message delivery

```mermaid
stateDiagram-v2
    [*] --> queued: sent
    queued --> pasting: urgent now, or queued at an idle prompt
    pasting --> pasting: pasted again after a restart
    pasting --> delivered: pasted with Enter
    delivered --> read: ack or reply
    queued --> read: ack or reply before it was pasted
    pasting --> failed: pasting kept failing
    queued --> expired: the recipient is gone
    read --> [*]
    failed --> [*]
    expired --> [*]
```

| From | Event | Guard | To | Basis |
| --- | --- | --- | --- | --- |
| queued | paste | - | pasting | doc |
| pasting | paste | - | pasting | doc |
| pasting | pasted | - | delivered | doc |
| delivered | read | - | read | doc |
| queued | read | - | read | doc |
| pasting | fail | - | failed | doc |
| queued | expire | - | expired | doc |

## Approval

```mermaid
stateDiagram-v2
    [*] --> pending: asked
    pending --> approved: you approve
    pending --> changes_requested: you request changes
    pending --> rejected: you reject
    pending --> answered: you answer
    pending --> acknowledged: you acknowledge
    pending --> cancelled: nobody waits for it
    pending --> stale: its session was cut off (added)
    approved --> [*]
    changes_requested --> [*]
    rejected --> [*]
    answered --> [*]
    acknowledged --> [*]
    cancelled --> [*]
    stale --> [*]
```

| From | Event | Guard | To | Basis |
| --- | --- | --- | --- | --- |
| pending | approve | - | approved | doc |
| pending | request_changes | - | changes_requested | doc |
| pending | reject | - | rejected | doc |
| pending | answer | - | answered | doc |
| pending | acknowledge | - | acknowledged | doc |
| pending | cancel | - | cancelled | doc |
| pending | stale | - | stale | added |
