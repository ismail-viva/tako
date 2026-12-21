-- Agents no longer work on a branch and worktree of their own ("own" mode): every agent on a
-- track works in the task's worktree for that workspace (KEY/<ws>) on the task branch, and
-- delivery merges only task branches. The worktree_mode columns keep 'own' in their CHECK lists
-- until a later table rebuild; after this only closed sessions hold it.
--
-- A task still going with agents on their own branches would deliver without their commits, so
-- it waits Blocked for you, remembering where it was: merge its <task branch>--<agent> branches
-- into the task branch, unblock it and resume the stage. Those sessions close, and their open
-- stage attempts are cancelled with their tracks blocked on them, so the stage starts again in
-- the shared worktree.

CREATE TEMP TABLE own_task (task_id TEXT PRIMARY KEY, from_state TEXT);

INSERT INTO own_task
    SELECT DISTINCT t.id, t.lifecycle_state FROM task t
    JOIN agent_session s ON s.task_id = t.id
    WHERE s.worktree_mode = 'own' AND s.closed_at IS NULL
      AND t.lifecycle_state IN ('ready', 'in_progress', 'awaiting_approval');

INSERT INTO task_transition (id, task_id, from_state, to_state, event, actor_kind, reason)
    SELECT substr(task_id, 1, 10) || substr(hex(randomblob(8)), 1, 16), task_id, from_state,
           'blocked', 'migrate', 'migration',
           'needs attention: agents worked on their own branches; merge them into the task branch, then unblock'
    FROM own_task;

UPDATE task SET lifecycle_state = 'blocked',
       blocked_from_state = (SELECT from_state FROM own_task o WHERE o.task_id = task.id)
    WHERE id IN (SELECT task_id FROM own_task);

DROP TABLE own_task;

UPDATE workspace_execution SET status = 'blocked'
    WHERE status IN ('pending', 'running', 'waiting')
      AND id IN (SELECT workspace_execution_id FROM stage_execution
                 WHERE status IN ('pending', 'running', 'waiting')
                   AND session_id IN (SELECT id FROM agent_session
                                      WHERE worktree_mode = 'own' AND closed_at IS NULL));

UPDATE stage_execution SET status = 'cancelled', finished_at = {{now}},
       error = 'agents no longer work on their own branches; resume the stage'
    WHERE status IN ('pending', 'running', 'waiting')
      AND session_id IN (SELECT id FROM agent_session
                         WHERE worktree_mode = 'own' AND closed_at IS NULL);

UPDATE agent_session SET status = 'closed', closed_at = {{now}}, closed_reason = 'unassigned'
    WHERE worktree_mode = 'own' AND closed_at IS NULL;

UPDATE task_workspace SET worktree_mode = 'shared' WHERE worktree_mode = 'own';
UPDATE task_workspace_agent SET worktree_mode = NULL WHERE worktree_mode = 'own';
UPDATE agent SET default_worktree_mode = 'shared' WHERE default_worktree_mode = 'own';
