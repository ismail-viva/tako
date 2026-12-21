-- The legacy task engine (planner work items, queue, assignment, QA and its delivery) is gone:
-- every task runs on the workflow engine. task.status, the work_mode table, task.work_mode_id
-- and the work_item table stay until a later migration rebuilds those tables; nothing reads or
-- moves them any more (new tasks keep status 'backlog').
--
-- Tasks still on the old path move over:
-- - not started yet (backlog, clarifying, todo, planned): back to Inbox, where you set up their
--   workspaces, workflows and agents and approve them;
-- - started (in progress, testing, in review, awaiting approval, merging, blocked): Blocked,
--   remembering Ready, with the reason below. Their branches and worktrees stay as they are;
--   unblocking sends the task to Ready and the scheduler starts a fresh run on its workflows.
-- - finished (done, cancelled, archived): only the engine changes.
-- Each move gets a task_transition row (actor: migration). The ids keep the task id's time part
-- and add 16 random hex digits (valid Crockford base32), so they don't clash with the 0007
-- backfill rows, which reuse the task id.

CREATE TEMP TABLE legacy_move (task_id TEXT PRIMARY KEY, from_state TEXT, to_state TEXT, reason TEXT);

INSERT INTO legacy_move
    SELECT id, lifecycle_state, 'inbox',
           'the old pipeline was removed; set it up again in Inbox to run it on workflows'
    FROM task
    WHERE engine = 'legacy' AND status IN ('backlog', 'clarifying', 'todo', 'planned');

INSERT INTO legacy_move
    SELECT id, lifecycle_state, 'blocked',
           'needs attention: the old pipeline was removed; check the branch, then unblock to run it on workflows'
    FROM task
    WHERE engine = 'legacy'
      AND status IN ('in_progress', 'testing', 'in_review', 'awaiting_approval', 'merging', 'blocked');

INSERT INTO task_transition (id, task_id, from_state, to_state, event, actor_kind, reason)
    SELECT substr(task_id, 1, 10) || substr(hex(randomblob(8)), 1, 16), task_id, from_state,
           to_state, 'migrate', 'migration', reason
    FROM legacy_move WHERE from_state IS NOT to_state;

UPDATE task SET lifecycle_state = 'inbox', needs_answer = 0, blocked_from_state = NULL
    WHERE id IN (SELECT task_id FROM legacy_move WHERE to_state = 'inbox');
UPDATE task SET lifecycle_state = 'blocked', needs_answer = 0, blocked_from_state = 'ready'
    WHERE id IN (SELECT task_id FROM legacy_move WHERE to_state = 'blocked');
UPDATE task SET engine = 'workflow' WHERE engine = 'legacy';

-- Their runs on the built-in legacy workflow end; a fresh run starts after the unblock.
UPDATE stage_execution SET status = 'cancelled', finished_at = {{now}},
       error = 'the old pipeline was removed'
    WHERE status IN ('pending', 'running', 'waiting')
      AND workspace_execution_id IN (
        SELECT we.id FROM workspace_execution we JOIN execution_run r ON r.id = we.run_id
        WHERE r.task_id IN (SELECT task_id FROM legacy_move));
UPDATE workspace_execution SET status = 'cancelled', finished_at = {{now}}
    WHERE status IN ('pending', 'running', 'waiting', 'blocked')
      AND run_id IN (SELECT id FROM execution_run WHERE task_id IN (SELECT task_id FROM legacy_move));
UPDATE execution_run SET status = 'cancelled', finished_at = {{now}}
    WHERE status = 'running' AND task_id IN (SELECT task_id FROM legacy_move);
UPDATE delivery_run SET status = 'cancelled', finished_at = {{now}}
    WHERE status IN ('pending', 'running', 'awaiting_approval')
      AND task_id IN (SELECT task_id FROM legacy_move);

DROP TABLE legacy_move;

-- The old pipeline's settings: queueing, assignment, plan approval, required checks, the engine
-- switch, and the retry, QA and stall limits of its health and QA reactors. Their rows would no
-- longer validate (config export then import would refuse them).
DELETE FROM setting WHERE key IN (
    'automation.auto_queue',
    'automation.auto_assign',
    'automation.plan_approval',
    'automation.required_checks',
    'automation.workflow_engine',
    'automation.max_retries',
    'automation.max_qa_iterations',
    'automation.stall_minutes'
);
