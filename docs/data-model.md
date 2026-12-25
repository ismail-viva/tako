# Data model: the multi-workspace flow

The tables behind a task's way through its workflow, on top of the projects, workspaces, tasks, agents and sessions. Every table and column is in `crates/tako-db/migrations/`; this page says what each table is for and how they connect. Decisions are in [ADR 3](adr/0003-workflow-engine.md), statuses in [state machines](state-machines.md).

## Configuration

| Table | Holds |
| --- | --- |
| `task_type` | Kinds of work (feature, bug fix, chore...): name, icon, colour, default workflow, required workspaces, custom fields. Built-ins are seeded from tako-core. |
| `workflow_definition` | A workflow by name, global or project-scoped, with its current published version. One built-in definition per template. |
| `workflow_version` | One immutable version of a definition's document (`graph_json`): draft, published or retired. It holds a `balanced` graph and optional `economy` and `performance` ones, each with stages, groups and edges ([ADR 4](adr/0004-workflow-graphs-per-profile.md)). |
| `role` | The roles an agent or a stage can have, by code: the built-in ones and yours. `agent.role`, `task_workspace_agent.role` and `project_role_default.role` refer to it. |
| `stage_type` | Your own stage types: code, name, guidance and the fields such a stage passes on. The built-in types are in tako-core. |
| `agent.model_economy`, `model_performance` | An agent's model on those profiles; empty means `model`, the Balanced one. |
| `workflow_mapping` | Which workflow a task type uses at a level: `source`, `project_workspace`, `workspace` or `project`. |
| `setting` | A setting at a scope; it resolves from the most specific scope that sets it (task, source, agent, workspace, project, then global). |

## Tasks and intake

| Table or column | Holds |
| --- | --- |
| `task_source` | Where tasks come from: manual (one per project), GitHub, GitLab, Slack, Planio; config (never tokens), filters, policies such as `auto_approve`, sync cursor. |
| `task_external_ref` | The issue or message a task was imported from, for re-sync and write-back. |
| `task.lifecycle_state`, `blocked_from_state`, `needs_answer`, `progress`, `labels_json`, `fields_json` | The board state and card fields. |
| `task.task_type_id`, `task.source_id` | The task's type and source. |
| `task_transition` | Every lifecycle move: from, to, event, who (you, an agent, a rule, the scheduler or a source) and why. |
| `intake_decision` | Each field intake decided (type, workspaces, workflow, agents, priority...), by the agent or by you, with reason and confidence. Your newest decision wins. |
| `intake_decision` field `request` | The words a task was made from, kept when the Writer rewrites it. |
| `task.profile` | The profile you set for the task; empty means its project's, then the global setting `automation.profile`. |
| `task.autonomy` | When Tako asks you about this task; null means the project's `automation.autonomy`. |
| `task.create_mode` | How the task gets written: `rewrite` (the Writer) or `goal` (the Analyst asks first). |
| `task_workspace.workflow_override_id`, `depends_on_task_workspace_id`, `target_branch`, `recommended_by` | Per-workspace override, the workspace it waits for, where it merges, and who picked it. |

## Execution and delivery

| Table | Holds |
| --- | --- |
| `execution_run` | One attempt at the whole task (work you send back continues the same run). At most one active run per task. `send_backs` counts the times a failed merge sent it back by itself. `profile` is the one it started on and keeps. |
| `workspace_execution` | A track: one task workspace in a run, with the workflow version it snapshotted, the level it resolved from, status, progress and current stage. `reopened_at`, `reopened_stage` and `reopen_note` say when it was sent back, where it started again and what must change; earlier attempts don't count against its retries. |
| `stage_execution` | One attempt of one stage on a track: agent, session, inputs, outputs, artifacts, result, deadline, and the handoff it received. Retries and loops add attempts. |
| `stage_execution.start_commit`, `end_commit` | The commit the worktree was on when the attempt started and when it ended. |
| `stage_file` | One file an attempt changed since its start commit, committed or not: added, modified or deleted, with the lines added and removed. Read with git when the agent ends the stage; at most 500 per attempt. Stages running at the same time in one workspace share a worktree, so each lists what both changed. |
| `task_workspace.base_branch`, `base_subject`, `base_author`, `base_committed_at`, `base_moved` | Where the work branch started: the branch, what `base_commit` says, and how many commits the branch has now that the work doesn't. `commits_read_at` is when takod last read the branch. |
| `task_commit` | A commit on a task's branch in one workspace: hash, parents, message, author, time and the stage attempt that was running then. Commits that came in from the base branch aren't listed. One that was amended or rebased away stays, with `dropped_at`. |
| `commit_file` | One file a commit changed against its first parent, at most 500 per commit. |
| `uncommitted_file` | One file changed in the worktree of a running stage since its last commit. |
| `agent_handoff` | The summary passed when the next stage on a track runs with another agent. |
| `delivery_run` | Delivery of a finished run: the pipeline snapshot (merge approval, release tag, cleanup, per-workspace health and deploy) and its status. |
| `delivery_step` | One step of a delivery run (changes ready, a trial merge per workspace, merge approval, a merge per workspace, deploy, release, cleanup, complete) with its result: the commit and tree that were tried and checked, what the check was and how long it took. |
| `check_run.stage_execution_id` | The stage that made the check: the one its session was running. |
| `approval.type` | What it asks: `task` (start it?), `plan` (build by this plan?), `merge`, `problem` (it is stuck), `work` (a Human Approval stage), `clarification`, `blocker` or `permission`. |
| `approval.workspace_id` | The workspace whose check command Tako couldn't find and asks you for. |
| `approval.stage_execution_id` | The waiting attempt of a manual stage (Human Approval) that a `work` approval asks you about; deciding the approval ends the attempt. |
| `agent_session` | Unique per live task + workspace + agent, so stages reuse one session. Every session works in the task's worktree for its workspace (`worktree_mode` is `shared`). `model` is the one it was created with and keeps when it resumes. |
| `message.kind` | `message` between agents and you, `prompt` for a job Tako types whole into a session (kept until it is delivered, so a restart never loses it), `nudge` for a reminder. |

## Built-in agents, delivery and archiving

- `agent.builtin` names the agents Tako ships (`lead`, `writer`, `analyst`, `developer`, `tester`, `reviewer`); they are added once and never overwritten unless you reset one.
- The `delivery.*` settings are per project; there is no global value.
- `project.lead_agent_id` says who leads a project.
- `prompt_template.kind` `collaboration` is the template every stage's prompt uses for how agents ask and answer each other.
- `archive.set` sets and clears `archived_at` on `project`, `task_type`, `workflow_definition`, `cli_adapter` and `prompt_template`; an archived agent is `status = 'retired'` and an archived task is in the `archived` lifecycle state.
- `transcript_entry.model` and its token split (`input_tokens`, `cache_write_tokens`, `cache_write_long_tokens`, `cache_read_tokens`, `output_tokens`) are what the Usage page counts.

## Old history

Once a day takod removes what is older than `data.keep_days`: activity that every reactor has read and that isn't about a task still under way, the transcripts and terminal pictures of finished tasks (their token counts stay for Usage), and the backups Tako made by itself before a restore. Your own backups stay.

## The schema and its version

`0001_initial.sql` is the first schema. Every later change is a new numbered migration after it, run at the next start; `user_version` holds the last one that ran.

Every database Tako makes carries the `application_id` `0x54414B4F` ("TAKO"). Builds up to 0.1.0-rc.1 didn't set it. takod refuses a database, or a backup, without it: it names the file, changes nothing and exits with code 4, and the app and `tako` say what to do. [Starting with a new database](development.md#starting-with-a-new-database) has the steps.
