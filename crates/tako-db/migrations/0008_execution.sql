-- Multi-workspace flow, part 3 (plan step 9.5): execution runs, one track per task workspace,
-- stage executions with attempts, agent handoffs, delivery runs and steps, the live session key
-- (task + workspace + agent), and a legacy workflow that tasks already running finish on.

CREATE TABLE execution_run (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    -- 1, 2, 3... per task; a new run only when you re-run or request changes.
    run_no INTEGER NOT NULL CHECK (run_no >= 1),
    status TEXT NOT NULL DEFAULT 'running' CHECK ({{enum execution_run.status}}),
    reason TEXT,
    started_at INTEGER,
    finished_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (task_id, run_no)
) STRICT;
-- At most one active run per task.
CREATE UNIQUE INDEX execution_run_active ON execution_run (task_id) WHERE status = 'running';

CREATE TABLE workspace_execution (
    id TEXT PRIMARY KEY NOT NULL,
    run_id TEXT NOT NULL REFERENCES execution_run (id) ON DELETE CASCADE,
    task_workspace_id TEXT NOT NULL REFERENCES task_workspace (id) ON DELETE CASCADE,
    -- The version snapshotted when the track started; a running track never follows later edits.
    workflow_version_id TEXT NOT NULL REFERENCES workflow_version (id),
    -- Which level of the resolution chain picked it.
    resolved_from TEXT NOT NULL CHECK ({{enum workspace_execution.resolved_from}}),
    status TEXT NOT NULL DEFAULT 'pending' CHECK ({{enum workspace_execution.status}}),
    -- Percent of required stages done.
    progress INTEGER NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 100),
    current_stage_key TEXT,
    started_at INTEGER,
    finished_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (run_id, task_workspace_id)
) STRICT;
CREATE INDEX workspace_execution_task_workspace ON workspace_execution (task_workspace_id);
CREATE INDEX workspace_execution_version ON workspace_execution (workflow_version_id);
CREATE INDEX workspace_execution_status ON workspace_execution (status);

CREATE TABLE stage_execution (
    id TEXT PRIMARY KEY NOT NULL,
    workspace_execution_id TEXT NOT NULL
        REFERENCES workspace_execution (id) ON DELETE CASCADE,
    -- The stage's key in the snapshotted graph.
    stage_key TEXT NOT NULL CHECK (stage_key <> ''),
    -- Retries and loops add attempts; the scheduler claims a start by inserting the row, so the
    -- unique key below stops a duplicate start (after a restart too).
    attempt INTEGER NOT NULL CHECK (attempt >= 1),
    agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    -- The task + workspace + agent session that ran it.
    session_id TEXT REFERENCES agent_session (id) ON DELETE SET NULL,
    status TEXT NOT NULL DEFAULT 'pending' CHECK ({{enum stage_execution.status}}),
    -- A named result the stage reported (for conditional transitions).
    result TEXT,
    inputs_json TEXT NOT NULL DEFAULT '{}'
        CHECK (json_valid(inputs_json) AND json_type(inputs_json) = 'object'),
    outputs_json TEXT NOT NULL DEFAULT '{}'
        CHECK (json_valid(outputs_json) AND json_type(outputs_json) = 'object'),
    artifacts_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(artifacts_json) AND json_type(artifacts_json) = 'array'),
    error TEXT,
    started_at INTEGER,
    finished_at INTEGER,
    -- When a running attempt counts as failed (the stage's timeout).
    deadline_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (workspace_execution_id, stage_key, attempt)
) STRICT;
CREATE INDEX stage_execution_status ON stage_execution (status);
CREATE INDEX stage_execution_agent ON stage_execution (agent_id);
CREATE INDEX stage_execution_session ON stage_execution (session_id);

CREATE TABLE agent_handoff (
    id TEXT PRIMARY KEY NOT NULL,
    from_stage_execution_id TEXT NOT NULL REFERENCES stage_execution (id) ON DELETE CASCADE,
    to_stage_execution_id TEXT REFERENCES stage_execution (id) ON DELETE CASCADE,
    from_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    to_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    summary TEXT NOT NULL,
    artifacts_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(artifacts_json) AND json_type(artifacts_json) = 'array'),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    CHECK (to_stage_execution_id IS NULL OR to_stage_execution_id <> from_stage_execution_id)
) STRICT;
CREATE INDEX agent_handoff_from ON agent_handoff (from_stage_execution_id);
CREATE INDEX agent_handoff_to ON agent_handoff (to_stage_execution_id);

CREATE TABLE delivery_run (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    run_id TEXT REFERENCES execution_run (id) ON DELETE SET NULL,
    -- The delivery pipeline as it was when delivery began.
    pipeline_json TEXT NOT NULL
        CHECK (json_valid(pipeline_json) AND json_type(pipeline_json) = 'object'),
    status TEXT NOT NULL DEFAULT 'pending' CHECK ({{enum delivery_run.status}}),
    started_at INTEGER,
    finished_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX delivery_run_task ON delivery_run (task_id);
CREATE INDEX delivery_run_run ON delivery_run (run_id);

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
CREATE UNIQUE INDEX delivery_step_unique
    ON delivery_step (delivery_run_id, ifnull(task_workspace_id, ''), step);
CREATE INDEX delivery_step_task_workspace ON delivery_step (task_workspace_id);

{{updated_at_triggers}}

-- Work items and checks belong to the stage that made them.
ALTER TABLE work_item ADD COLUMN stage_execution_id TEXT
    REFERENCES stage_execution (id) ON DELETE SET NULL;
ALTER TABLE check_run ADD COLUMN stage_execution_id TEXT
    REFERENCES stage_execution (id) ON DELETE SET NULL;
CREATE INDEX work_item_stage_execution ON work_item (stage_execution_id);
CREATE INDEX check_run_stage_execution ON check_run (stage_execution_id);

-- Sessions: one live session per task + workspace + agent (role no longer splits sessions). A
-- pair that would share the key keeps its newest session; the older one closes as replaced.
UPDATE agent_session SET
    status = 'closed',
    closed_at = {{now}},
    closed_reason = 'new_session'
WHERE closed_at IS NULL AND task_workspace_id IS NOT NULL AND id NOT IN (
    SELECT max(id) FROM agent_session
    WHERE closed_at IS NULL AND task_workspace_id IS NOT NULL
    GROUP BY task_id, task_workspace_id, agent_id
);
CREATE UNIQUE INDEX agent_session_live_scope
    ON agent_session (task_id, task_workspace_id, agent_id)
    WHERE closed_at IS NULL AND task_workspace_id IS NOT NULL;

-- The legacy pipeline as a built-in workflow, with the fixed ids tako-db's seed gives the
-- `legacy` template (a test checks the ids and the graph against tako-core).
INSERT INTO workflow_definition
    (id, scope, scope_id, name, description, template_code, is_builtin, created_at, updated_at)
VALUES (
    '01M9PB6000MYZZFV4RKQTFQDAJ', 'global', '', 'Legacy pipeline',
    'The fixed flow before workflows: implement, test, review, fix, verify', 'legacy', 1,
    1797120000000, 1797120000000
);
INSERT INTO workflow_version
    (id, definition_id, version, status, graph_json, published_at, created_at, updated_at)
VALUES (
    '01M9PB600037FEN98T7KTS5J3S', '01M9PB6000MYZZFV4RKQTFQDAJ', 1, 'published',
    '{"format":1,"stages":[{"key":"implement","name":"Implement","type":"build","role":"developer"},{"key":"test","name":"Test","type":"test","role":"tester"},{"key":"review","name":"Review","type":"review","role":"reviewer"},{"key":"fix","name":"Fix","type":"fix","role":"developer","optional":true,"on_failure":"skip","inputs":["test","review"]},{"key":"verify","name":"Verify","type":"validate","role":"tester"}],"transitions":[{"from":"test","to":"fix","on":"fail"},{"from":"review","to":"fix","on":"fail"},{"from":"review","to":"verify","on":"pass"},{"from":"fix","to":"test","on":"pass","max_attempts":3}]}',
    1797120000000, 1797120000000, 1797120000000
);
UPDATE workflow_definition SET current_version_id = '01M9PB600037FEN98T7KTS5J3S'
    WHERE id = '01M9PB6000MYZZFV4RKQTFQDAJ';

-- Tasks running the old pipeline get run 1 on it, one track per workspace (ids reuse the task's
-- and the task workspace's). The old machine keeps driving them; stage rows start with the
-- engine.
INSERT INTO execution_run (id, task_id, run_no, status, reason, started_at)
    SELECT id, id, 1, 'running', 'legacy pipeline', ifnull(started_at, {{now}}) FROM task
    WHERE status IN ('in_progress', 'testing', 'in_review', 'merging');
INSERT INTO workspace_execution
    (id, run_id, task_workspace_id, workflow_version_id, resolved_from, status, started_at)
    SELECT tw.id, tw.task_id, tw.id, '01M9PB600037FEN98T7KTS5J3S', 'legacy', 'running',
        ifnull(t.started_at, {{now}})
    FROM task_workspace tw JOIN task t ON t.id = tw.task_id
    WHERE t.status IN ('in_progress', 'testing', 'in_review', 'merging');
