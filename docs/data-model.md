# Data model: the multi-workspace flow

The tables the workflow engine adds (migrations 0006 to 0009 in `crates/tako-db/migrations`), on top of the projects, workspaces, tasks, agents and sessions from phases 1 to 8. Columns are in the migrations; this page says what each table is for and how they connect. Decisions are in [ADR 3](adr/0003-workflow-engine.md), statuses in [state machines](state-machines.md).

## Configuration (0006)

| Table | Holds |
| --- | --- |
| `task_type` | Kinds of work (feature, bug fix, chore...): name, icon, colour, default workflow, required workspaces, custom fields. Built-ins are seeded from tako-core. |
| `workflow_definition` | A workflow by name, global or project-scoped, with its current published version. One built-in definition per template. |
| `workflow_version` | One immutable version of a definition's document (`graph_json`): draft, published or retired. Format 2 holds a `balanced` graph and optional `economy` and `performance` ones, each with stages, groups and edges ([ADR 4](adr/0004-workflow-graphs-per-profile.md)). Versions stored in format 1 are never rewritten: they are read as format 2. |
| `role` (0031) | The roles an agent or a stage can have, by code: the built-in ones and yours. `agent.role`, `task_workspace_agent.role` and `project_role_default.role` refer to it. |
| `stage_type` (0031) | Your own stage types: code, name, guidance and the fields such a stage passes on. The built-in types are in tako-core. |
| `agent.model_economy`, `model_performance` (0031) | An agent's model on those profiles; empty means `model`, the Balanced one. |
| `workflow_mapping` | Which workflow a task type uses at a level: `source`, `project_workspace`, `workspace` or `project`. |
| `setting` | Gains the `source` and `task` scopes, so a setting resolves from the most specific scope that sets it (task, source, agent, workspace, project, then global). |

## Tasks and intake (0007, 0009)

| Table or column | Holds |
| --- | --- |
| `task_source` | Where tasks come from: manual (one per project), GitHub, GitLab, Slack, Planio; config (never tokens), filters, policies such as `auto_approve`, sync cursor. |
| `task_external_ref` | The issue or message a task was imported from, for re-sync and write-back. |
| `task.lifecycle_state`, `blocked_from_state`, `needs_answer`, `progress`, `labels_json`, `fields_json` | The board state and card fields. |
| `task.task_type_id`, `task.source_id` | The task's type and source. |
| `task_transition` | Every lifecycle move: from, to, event, who (you, an agent, a rule, the scheduler, a source or a migration) and why. |
| `intake_decision` | Each field intake decided (type, workspaces, workflow, agents, priority...), by the agent or by you, with reason and confidence. Your newest decision wins. |
| `intake_decision` field `request` | The words a task was made from, kept when the Writer rewrites it. |
| `task.profile` (0031) | The profile you set for the task; empty means its project's, then the global setting `automation.profile`. |
| `task.create_mode` (0017) | How the task gets written: `rewrite` (the Writer) or `goal` (the Analyst asks first). |
| `task_workspace.workflow_override_id`, `depends_on_task_workspace_id`, `target_branch`, `recommended_by` | Per-workspace override, the workspace it waits for, where it merges, and who picked it. |

## Execution and delivery (0008)

| Table | Holds |
| --- | --- |
| `execution_run` | One attempt at the whole task (a new one after you request changes). At most one active run per task. `profile` (0031) is the one it started on and keeps. |
| `workspace_execution` | A track: one task workspace in a run, with the workflow version it snapshotted, the level it resolved from, status, progress and current stage. |
| `stage_execution` | One attempt of one stage on a track: agent, session, inputs, outputs, artifacts, result, deadline, and the handoff it received (0023). Retries and loops add attempts. |
| `stage_execution.start_commit`, `end_commit` (0026) | The commit the worktree was on when the attempt started and when it ended. |
| `stage_file` (0026) | One file an attempt changed since its start commit, committed or not: added, modified or deleted, with the lines added and removed. Read with git when the agent ends the stage; at most 500 per attempt. Stages running at the same time in one workspace share a worktree, so each lists what both changed. |
| `task_workspace.base_branch`, `base_subject`, `base_author`, `base_committed_at`, `base_moved` (0027) | Where the work branch started: the branch, what `base_commit` says, and how many commits the branch has now that the work doesn't. `commits_read_at` is when takod last read the branch. |
| `task_commit` (0027) | A commit on a task's branch in one workspace: hash, parents, message, author, time and the stage attempt that was running then. Commits that came in from the base branch aren't listed. One that was amended or rebased away stays, with `dropped_at`. |
| `commit_file` (0027) | One file a commit changed against its first parent, at most 500 per commit. |
| `uncommitted_file` (0027) | One file changed in the worktree of a running stage since its last commit. |
| `agent_handoff` | The summary passed when the next stage on a track runs with another agent. |
| `delivery_run` | Delivery of a finished run: the pipeline snapshot (merge approval, release tag, cleanup, per-workspace health and deploy) and its status. |
| `delivery_step` | One step of a delivery run (changes ready, merge approval, a merge per workspace, deploy, release, cleanup, complete) with its result. |
| `work_item.stage_execution_id`, `check_run.stage_execution_id` | The stage that made the item or check (a check belongs to the stage its session was running). |
| `approval.stage_execution_id` (0013) | The waiting attempt of a manual stage (Human Approval) that a `work` approval asks you about; deciding the approval ends the attempt. |
| `agent_session` | Now unique per live task + workspace + agent, so stages reuse one session. Every session works in the task's worktree for its workspace (`worktree_mode` is `shared`; migration 0014 retired `own`, per-agent branches). `model` (0032) is the one it was created with and keeps when it resumes. |

| `message.kind` (0016) | `message` between agents and you, `prompt` for a job Tako types whole into a session (kept until it is delivered, so a restart never loses it), `nudge` for a reminder. |

The legacy pipeline is seeded as the `legacy` workflow, and tasks that were running when the flow changed got run 1 on it, so the Run tab shows them too.

## Built-in agents and delivery per project (0017)

`agent.builtin` names the agents Tako ships (`lead`, `writer`, `analyst`, `developer`, `tester`, `reviewer`); they are added once and never overwritten unless you reset one. The `delivery.*` settings lost their global scope: a value set for all projects was copied to every project that had none of its own.

Migration 0018 then dropped fields nothing acted on: `project.status`, `workspace.remote_url`, the `planner` role default (`project.lead_agent_id` says who leads; a project without one got its first planner default) and a workspace's own `delivery.deploy_env` (the project's stays).

Migration 0019 dropped what nothing read: 33 settings (all of the terminal, watch and transcript ones among them), the `intake`, `review_summary`, `clarification` and `definition_of_done` prompt templates, six shortcut commands that did nothing, `agent.reports_to_agent_id`, `agent.capabilities_json`, every permission flag but `may_message_user`, and the `file_claim` table.

Migration 0025 rebuilt `prompt_template` so its kind takes `collaboration`, the template every stage's prompt uses for how agents ask and answer each other.

Migration 0020 added `archived_at` to `cli_adapter` and `prompt_template`. `archive.set` sets and clears it, as it does for `project`, `task_type` and `workflow_definition`; an archived agent is `status = 'retired'` and an archived task is in the `archived` lifecycle state.

## The old pipeline retired (0012)

Migration 0033 added `workflow` to the places a keybinding can work in, for the workflow editor.

Migration 0030 removed the shortcuts of the separate transcript screen (`session.transcript`, `watch.filter_tool`, `watch.filter_path`, and `h`, `l`, `o` and `x` in Watch). The next start adds the new ones: `g g`, `G`, `g T` and `g f`.

Migration 0029 added `model` and the token split (`input_tokens`, `cache_write_tokens`, `cache_write_long_tokens`, `cache_read_tokens`, `output_tokens`) to `transcript_entry`, for the models and costs on the Usage page. Entries stored before it leave them empty.

Migration 0012 moved every task left on the old pipeline to the workflow engine: tasks not started yet (backlog, clarifying, todo, planned) went back to Inbox; started ones (in progress, testing, in review, awaiting approval, merging, blocked) went to Blocked, back to Ready when you unblock them, with their legacy runs cancelled.

Migration 0015 then dropped what was left of it: `task.status` (`lifecycle_state` is the only status a task has), `task.engine`, `task.plan_approval`, `task.work_mode_id`, `task_type.work_mode_code` and the `work_mode` table. A task with no type got the one its work mode maps to, and prompt templates that used the `work_mode.*` variables got the Standard mode's text. The `work_item` tables stay for the history of older tasks (the task detail still shows it); nothing writes them.
