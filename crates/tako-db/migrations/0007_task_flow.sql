-- Multi-workspace flow, part 2 (plan step 9.4): task sources, the task lifecycle columns,
-- per-workspace flow columns, lifecycle transitions, intake decisions and external refs.
--
-- Rows the backfill adds reuse the id of the row they come from (a project's manual source has
-- the project's id, a task's first transition the task's id): ids are ULIDs, which SQL can't
-- make, and each table has its own id space.

CREATE TABLE task_source (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK ({{enum task_source.kind}}),
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    -- Connection details (repository, labels...), never tokens: those live in the OS keychain.
    config_json TEXT NOT NULL DEFAULT '{}'
        CHECK (json_valid(config_json) AND json_type(config_json) = 'object'),
    filters_json TEXT NOT NULL DEFAULT '{}'
        CHECK (json_valid(filters_json) AND json_type(filters_json) = 'object'),
    -- The lifecycle state new items start in.
    initial_state TEXT NOT NULL DEFAULT 'inbox' CHECK ({{enum task_source.initial_state}}),
    default_type_id TEXT REFERENCES task_type (id) ON DELETE SET NULL,
    default_workflow_id TEXT REFERENCES workflow_definition (id) ON DELETE SET NULL,
    default_priority INTEGER CHECK (default_priority BETWEEN 0 AND 4),
    -- Auto-import, auto-approve, auto-start and assignment policies.
    policies_json TEXT NOT NULL DEFAULT '{}'
        CHECK (json_valid(policies_json) AND json_type(policies_json) = 'object'),
    sync_cursor TEXT,
    last_synced_at INTEGER,
    archived_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (project_id, name)
) STRICT;
-- One manual source per project.
CREATE UNIQUE INDEX task_source_manual ON task_source (project_id) WHERE kind = 'manual';

CREATE TABLE task_external_ref (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    source_id TEXT NOT NULL REFERENCES task_source (id) ON DELETE CASCADE,
    external_id TEXT NOT NULL CHECK (external_id <> ''),
    url TEXT,
    synced_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (source_id, external_id)
) STRICT;
CREATE INDEX task_external_ref_task ON task_external_ref (task_id);

CREATE TABLE task_transition (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    -- Null for the first row of a task.
    from_state TEXT CHECK ({{enum task_transition.from_state}}),
    to_state TEXT NOT NULL CHECK ({{enum task_transition.to_state}}),
    -- The tako-core lifecycle event, or `migrate` for the backfill.
    event TEXT NOT NULL,
    actor_kind TEXT NOT NULL CHECK ({{enum task_transition.actor_kind}}),
    -- The agent, rule or source behind the move, when there is one.
    actor_id TEXT,
    reason TEXT,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX task_transition_task ON task_transition (task_id, created_at);

CREATE TABLE intake_decision (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    -- Set when the decision is about one workspace (its workflow or stage agents).
    task_workspace_id TEXT REFERENCES task_workspace (id) ON DELETE CASCADE,
    -- What was decided: type, workspaces, workflow, agent, priority, criteria...
    field TEXT NOT NULL CHECK (field <> ''),
    value_json TEXT NOT NULL CHECK (json_valid(value_json)),
    reason TEXT,
    -- Percent, for agent decisions.
    confidence INTEGER CHECK (confidence BETWEEN 0 AND 100),
    decided_by TEXT NOT NULL CHECK ({{enum intake_decision.decided_by}}),
    -- A human edit points at the decision it overrides; the AI's record stays.
    overrides_id TEXT REFERENCES intake_decision (id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    CHECK (overrides_id IS NULL OR overrides_id <> id)
) STRICT;
CREATE INDEX intake_decision_task ON intake_decision (task_id, field);
CREATE INDEX intake_decision_workspace ON intake_decision (task_workspace_id);
CREATE INDEX intake_decision_overrides ON intake_decision (overrides_id);

{{updated_at_triggers}}

-- Task: type, source, lifecycle and the new card fields. status stays (read-only for one
-- release); a trigger keeps the lifecycle in step while the old pipeline still moves status.
ALTER TABLE task ADD COLUMN task_type_id TEXT REFERENCES task_type (id) ON DELETE SET NULL;
ALTER TABLE task ADD COLUMN source_id TEXT REFERENCES task_source (id) ON DELETE SET NULL;
ALTER TABLE task ADD COLUMN lifecycle_state TEXT NOT NULL DEFAULT 'inbox'
    CHECK ({{enum task.lifecycle_state}});
ALTER TABLE task ADD COLUMN blocked_from_state TEXT CHECK ({{enum task.blocked_from_state}});
-- The Backlog "Needs answer" badge (was the clarifying status).
ALTER TABLE task ADD COLUMN needs_answer INTEGER NOT NULL DEFAULT 0 CHECK (needs_answer IN (0, 1));
-- Percent of required stages done across the task's workspace tracks.
ALTER TABLE task ADD COLUMN progress INTEGER NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 100);
ALTER TABLE task ADD COLUMN labels_json TEXT NOT NULL DEFAULT '[]'
    CHECK (json_valid(labels_json) AND json_type(labels_json) = 'array');
-- Values for the task type's custom fields.
ALTER TABLE task ADD COLUMN fields_json TEXT NOT NULL DEFAULT '{}'
    CHECK (json_valid(fields_json) AND json_type(fields_json) = 'object');
CREATE INDEX task_by_lifecycle ON task (project_id, lifecycle_state, priority);
CREATE INDEX task_by_type ON task (task_type_id);
CREATE INDEX task_by_source ON task (source_id);

-- Task workspace: its own workflow override, cross-workspace dependency, target branch and who
-- picked it.
ALTER TABLE task_workspace ADD COLUMN workflow_override_id TEXT
    REFERENCES workflow_definition (id) ON DELETE SET NULL;
ALTER TABLE task_workspace ADD COLUMN depends_on_task_workspace_id TEXT
    REFERENCES task_workspace (id) ON DELETE SET NULL;
ALTER TABLE task_workspace ADD COLUMN target_branch TEXT;
ALTER TABLE task_workspace ADD COLUMN recommended_by TEXT
    CHECK ({{enum task_workspace.recommended_by}});
CREATE INDEX task_workspace_depends_on ON task_workspace (depends_on_task_workspace_id);
CREATE INDEX task_workspace_workflow_override ON task_workspace (workflow_override_id);

-- Backfill: a manual source per project (and for every new project), the lifecycle from the old
-- status, and one transition row per task.
INSERT INTO task_source (id, project_id, kind, name) SELECT id, id, 'manual', 'Manual' FROM project;
CREATE TRIGGER project_manual_source AFTER INSERT ON project FOR EACH ROW BEGIN
    INSERT INTO task_source (id, project_id, kind, name) VALUES (NEW.id, NEW.id, 'manual', 'Manual');
END;

UPDATE task SET
    source_id = project_id,
    needs_answer = (status = 'clarifying'),
    lifecycle_state = CASE status
        WHEN 'backlog' THEN 'inbox'
        WHEN 'clarifying' THEN 'backlog'
        WHEN 'todo' THEN 'ready'
        WHEN 'planned' THEN 'ready'
        WHEN 'in_progress' THEN 'in_progress'
        WHEN 'testing' THEN 'in_progress'
        WHEN 'in_review' THEN 'in_progress'
        WHEN 'merging' THEN 'in_progress'
        WHEN 'awaiting_approval' THEN 'awaiting_approval'
        WHEN 'blocked' THEN 'blocked'
        WHEN 'done' THEN 'done'
        ELSE 'archived'
    END;
-- The old schema doesn't say where a blocked task was; In Progress is where almost all were.
UPDATE task SET blocked_from_state = 'in_progress' WHERE lifecycle_state = 'blocked';
INSERT INTO task_transition (id, task_id, from_state, to_state, event, actor_kind, reason)
    SELECT id, id, NULL, lifecycle_state, 'migrate', 'migration', 'from status ' || status
    FROM task;

-- While the old pipeline still moves task.status, keep the lifecycle in step. A new task the
-- old way starts in backlog status: it waits in Inbox until intake moves its status on.
CREATE TRIGGER task_status_lifecycle AFTER UPDATE OF status ON task FOR EACH ROW
    WHEN NEW.status IS NOT OLD.status BEGIN
    UPDATE task SET
        needs_answer = (NEW.status = 'clarifying'),
        blocked_from_state = CASE WHEN NEW.status = 'blocked' THEN CASE OLD.status
            WHEN 'todo' THEN 'ready'
            WHEN 'planned' THEN 'ready'
            WHEN 'awaiting_approval' THEN 'awaiting_approval'
            ELSE 'in_progress'
        END END,
        lifecycle_state = CASE NEW.status
            WHEN 'backlog' THEN 'inbox'
            WHEN 'clarifying' THEN 'backlog'
            WHEN 'todo' THEN 'ready'
            WHEN 'planned' THEN 'ready'
            WHEN 'in_progress' THEN 'in_progress'
            WHEN 'testing' THEN 'in_progress'
            WHEN 'in_review' THEN 'in_progress'
            WHEN 'merging' THEN 'in_progress'
            WHEN 'awaiting_approval' THEN 'awaiting_approval'
            WHEN 'blocked' THEN 'blocked'
            WHEN 'done' THEN 'done'
            ELSE 'archived'
        END
    WHERE id = NEW.id;
END;
