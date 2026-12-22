# 3. Workflow engine: typed tasks run versioned workflows per workspace

Date: 2026-12-20

## Status

Accepted. Built in steps 9.1 to 13.1 of the multi-workspace flow plan (2026-12-19 to 2026-12-20); the end-to-end scenarios `workflow_two_repos` and `workflow_inheritance` run it in CI on Linux, Windows and macOS.

## Context

Until phase 8 every task ran one fixed pipeline: a planner split it into work items, developers built, a tester and a reviewer checked, and delivery merged. The pipeline lived in the legacy `task.status` machine and the orchestrator's queue, assign, QA and delivery reactors. Real work needed more: tasks that come from GitHub, GitLab, Slack or Planio, different kinds of work (a bug fix is not a feature), one task touching several repositories at once, and teams that want to shape the steps themselves.

Ismail agreed the plan's choices on 2026-12-19: GitHub and manual sources first, one agent session per task + workspace + agent, and tasks already running finish on the old flow.

## Decision

- **Lifecycle:** a task moves through eight board states (Inbox, Backlog, Ready, In Progress, Awaiting Approval, Blocked, Done, Archived) in `task.lifecycle_state`, through tako-core's lifecycle table, with a `task_transition` row for every move (see [state machines](../state-machines.md)).
- **Two engines side by side:** `task.engine` is `legacy` or `workflow`. Legacy tasks keep the old status pipeline; a trigger keeps their lifecycle in step. Workflow tasks are run by the scheduler and own their lifecycle directly. New tasks go to the workflow engine when `automation.workflow_engine` is on.
- **Sources and intake:** every task comes from a `task_source` (manual, GitHub, GitLab, Slack, Planio). The project's planner runs intake and answers with `tako intake submit`: type, workspaces with reasons, workflow and agents per workspace, criteria, priority, dependencies, open questions and confidence, each recorded as an `intake_decision`. Questions or low confidence route to Backlog, a source's `auto_approve` to Ready, anything else to the Inbox for you.
- **Workflows:** a workflow definition has immutable published versions, each a graph of typed stages (Analyze, Plan, Build, Test, Review, Validate, Fix, Human Approval...) with roles, inputs, retries, optional stages and conditional transitions with loop limits. Eight templates are built in; the builder edits drafts and publishes.
- **Resolution per workspace:** each task workspace resolves its workflow on its own, first match wins: the task's override, the source's, the project's mapping for that workspace, the workspace's, the project's, the task type's global default, then the generic fallback. A track snapshots the version it starts on and never follows later edits.
- **Execution:** a run has one track per task workspace. The scheduler starts stages within global, per-agent, per-track and per-workspace limits; a stage runs in its task + workspace + agent session (reused across stages and attempts), gets the inputs of earlier stages and a handoff when the agent changes, and ends with `tako stage done|fail`. Failures retry, follow fail transitions or block the task. A final Validate stage waits for every track.
- **Delivery:** when every track is done a delivery run merges each workspace in dependency order behind your merge approval (unless `automation.auto_merge`), verifies, runs health, deploy and release steps, and only then cleans up and marks the task Done.

## Consequences

- Two engines ran at once until 2026-12-21, when the legacy engine was removed (planner work items, queue, assignment, QA, its delivery and their settings, agent commands and the plan approval): every task now runs on workflows, and migration 0012 moved the tasks left on the old path (not started: back to Inbox; started: Blocked, back to Ready on unblock). Migration 0015 (2026-12-22) dropped `task.status`, `task.engine`, `task.plan_approval` and the work modes; the `work_item` tables stay as the history of older tasks.
- A workflow task only starts stages for agents assigned on its workspaces (by intake or the Inbox setup sheet); the saved agent-assignment settings are not read yet.
- Sessions are keyed by task + workspace + agent, so one agent's later stages on a workspace continue its earlier context; a different agent gets a written handoff instead.
- The end-to-end suite caught two bugs before release (agents could not finish stages or submit intake over the socket); new agent methods must be added to tako-proto's agent-mode list, which a test now checks.
