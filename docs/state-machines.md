# State machines

Generated from `crates/tako-core/src/machine/` by the `docs_match_the_tables` test (`TAKO_BLESS=1 cargo nextest run -p tako-core` rewrites this file). Statuses change only through these tables. Guards are in brackets. Edges marked "(added)" are not in the data model; Ismail agreed them on 2026-12-13 (PROGRESS.md, Decisions). The task lifecycle (8 board states) comes from the multi-workspace plan (2026-12-19); its "(added)" edges keep every state reachable, and unblocking returns to `task.blocked_from_state`.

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
    awaiting_approval --> in_progress: you request changes, back to Build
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
    archived --> backlog: you un-archive (added)
    archived --> done: you un-archive finished work (added)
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
| archived | unarchive | - | backlog | added |
| archived | unarchive_done | - | done | added |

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
    read --> [*]
    failed --> [*]
```

| From | Event | Guard | To | Basis |
| --- | --- | --- | --- | --- |
| queued | paste | - | pasting | doc |
| pasting | paste | - | pasting | doc |
| pasting | pasted | - | delivered | doc |
| delivered | read | - | read | doc |
| queued | read | - | read | doc |
| pasting | fail | - | failed | doc |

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
