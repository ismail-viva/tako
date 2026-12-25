-- When Tako asks you is one setting (`automation.autonomy`), with a task's own over it. Written
-- tasks, plans and blocked tasks ask through approvals like everything else, delivery tries the
-- merge before it asks, and finished work can go back to Build in the same run.
ALTER TABLE task ADD COLUMN autonomy TEXT CHECK ({{enum task.autonomy}});

-- How often this run's work was sent back by itself since you last had a say.
ALTER TABLE execution_run ADD COLUMN send_backs INTEGER NOT NULL DEFAULT 0
    CHECK (send_backs >= 0);

-- A track that was sent back: when, to which stage, and what that stage is told. Retries and
-- loops count from then on.
ALTER TABLE workspace_execution ADD COLUMN reopened_at INTEGER;
ALTER TABLE workspace_execution ADD COLUMN reopened_stage TEXT;
ALTER TABLE workspace_execution ADD COLUMN reopen_note TEXT NOT NULL DEFAULT '';

UPDATE setting SET key = 'automation.autonomy',
    value_json = CASE value_json WHEN 'true' THEN '"when_stuck"' ELSE '"before_merge"' END
WHERE key = 'automation.auto_merge';
-- Tako finds the check command in the repository, and tells you when a task is done.
UPDATE setting SET value_json = '""'
WHERE key = 'verify.command' AND scope = 'global' AND value_json = '"make test"';
UPDATE setting SET value_json = '["approval","blocker","clarification","done"]'
WHERE key = 'automation.notify_on' AND value_json = '["approval","blocker","clarification"]';

-- SQLite can't change a CHECK: these two are made again for their new kinds.
ALTER TABLE approval RENAME TO approval_old;
CREATE TABLE approval (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id),
    task_id TEXT REFERENCES task (id) ON DELETE CASCADE,
    requested_by_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    type TEXT NOT NULL CHECK ({{enum approval.type}}),
    title TEXT NOT NULL,
    body TEXT,
    options_json TEXT
        CHECK (options_json IS NULL
            OR (json_valid(options_json) AND json_type(options_json) = 'array')),
    status TEXT NOT NULL DEFAULT 'pending' CHECK ({{enum approval.status}}),
    answer TEXT,
    decision_note TEXT,
    notified_at INTEGER,
    decided_at INTEGER,
    session_id TEXT REFERENCES agent_session (id) ON DELETE SET NULL,
    stage_execution_id TEXT REFERENCES stage_execution (id) ON DELETE CASCADE,
    -- The workspace a question of Tako's own is about: how to check a merge there.
    workspace_id TEXT REFERENCES workspace (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
INSERT INTO approval (id, project_id, task_id, requested_by_agent_id, type, title, body,
                      options_json, status, answer, decision_note, notified_at, decided_at,
                      session_id, stage_execution_id, created_at, updated_at)
SELECT id, project_id, task_id, requested_by_agent_id, type, title, body, options_json, status,
       answer, decision_note, notified_at, decided_at, session_id, stage_execution_id, created_at,
       updated_at
FROM approval_old ORDER BY rowid;
DROP TABLE approval_old;
CREATE INDEX approval_status ON approval (status);
CREATE INDEX approval_project ON approval (project_id);
CREATE INDEX approval_task ON approval (task_id);
CREATE INDEX approval_session ON approval (session_id);
CREATE INDEX approval_stage_execution ON approval (stage_execution_id);
CREATE INDEX approval_workspace ON approval (workspace_id);

ALTER TABLE delivery_step RENAME TO delivery_step_old;
CREATE TABLE delivery_step (
    id TEXT PRIMARY KEY NOT NULL,
    delivery_run_id TEXT NOT NULL REFERENCES delivery_run (id) ON DELETE CASCADE,
    -- Null for a step of the whole task (the coordinated approval, completion).
    task_workspace_id TEXT REFERENCES task_workspace (id) ON DELETE CASCADE,
    step TEXT NOT NULL CHECK ({{enum delivery_step.step}}),
    -- Order within the run (workspaces merge in dependency order).
    position INTEGER NOT NULL CHECK (position >= 0),
    status TEXT NOT NULL DEFAULT 'pending' CHECK ({{enum delivery_step.status}}),
    detail_json TEXT NOT NULL DEFAULT '{}'
        CHECK (json_valid(detail_json) AND json_type(detail_json) = 'object'),
    started_at INTEGER,
    finished_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
INSERT INTO delivery_step (id, delivery_run_id, task_workspace_id, step, position, status,
                           detail_json, started_at, finished_at, created_at, updated_at)
SELECT id, delivery_run_id, task_workspace_id, step, position, status, detail_json, started_at,
       finished_at, created_at, updated_at
FROM delivery_step_old ORDER BY rowid;
DROP TABLE delivery_step_old;
CREATE UNIQUE INDEX delivery_step_unique
    ON delivery_step (delivery_run_id, ifnull(task_workspace_id, ''), step);
-- A delivery under way that hasn't merged anything starts over: its merges were never tried.
UPDATE approval SET status = 'cancelled'
WHERE type = 'merge' AND status = 'pending' AND task_id IN (
    SELECT task_id FROM delivery_run WHERE status IN ('running', 'awaiting_approval'));
UPDATE delivery_run SET status = 'pending', started_at = NULL
WHERE status IN ('running', 'awaiting_approval') AND NOT EXISTS (
    SELECT 1 FROM delivery_step s
    WHERE s.delivery_run_id = delivery_run.id AND s.step = 'merge' AND s.status = 'passed');
DELETE FROM delivery_step WHERE delivery_run_id IN (
    SELECT id FROM delivery_run WHERE status = 'pending');
CREATE INDEX delivery_step_task_workspace ON delivery_step (task_workspace_id);

{{updated_at_triggers}}
