-- 0002: the 9 work tables (data model "Tables": task, task_dependency, task_note,
-- task_workspace, task_workspace_agent, work_item, work_item_dependency, check_run, approval).
--
-- Same conventions as 0001. Two choices the data model leaves open:
--
-- * Foreign keys the doc gives no rule for are left as SQLite's NO ACTION rather than RESTRICT.
--   Both refuse to delete a parent that still has rows; NO ACTION checks at the end of the
--   statement, so deleting a project or a task still cascades through rows that point at each
--   other (a task's work items point at its task workspaces and check runs, which go in the same
--   delete). RESTRICT checks at once, so whether such a cascade passes would depend on the
--   order SQLite visits the child tables.
-- * task_note.session_id, check_run.session_id and approval.session_id point at agent_session,
--   which step 1.5 creates. SQLite refuses every write to a table whose foreign key names a
--   missing table, so 0003 adds those three columns with ALTER TABLE ADD COLUMN (nullable,
--   REFERENCES agent_session ON DELETE SET NULL) right after it creates agent_session.

CREATE TABLE task (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    -- KEY_PREFIX-n; checked against the project by task_key_is_next below.
    key TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    description TEXT,
    goal TEXT,
    scope TEXT,
    acceptance_criteria TEXT,
    definition_of_done TEXT,
    risks TEXT,
    status TEXT NOT NULL DEFAULT 'backlog' CHECK (status IN ('backlog', 'clarifying', 'todo', 'planned',
        'in_progress', 'testing', 'in_review', 'awaiting_approval', 'merging', 'blocked', 'done',
        'cancelled', 'archived')),
    blocked_reason TEXT,
    priority INTEGER NOT NULL DEFAULT 2 CHECK (priority BETWEEN 0 AND 4),
    work_mode_id TEXT NOT NULL REFERENCES work_mode (id),
    lead_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    branch_name TEXT NOT NULL,
    iteration INTEGER NOT NULL DEFAULT 1 CHECK (iteration >= 1),
    parent_task_id TEXT REFERENCES task (id) ON DELETE SET NULL,
    created_by_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    queued_at INTEGER,
    due_at INTEGER,
    started_at INTEGER,
    completed_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    CHECK (parent_task_id IS NULL OR parent_task_id <> id)
) STRICT;
-- Queue order: priority, then queued_at.
CREATE INDEX task_queue ON task (status, priority, queued_at);
CREATE INDEX task_project ON task (project_id);

-- Task keys are unique and gap-free per project: a new task takes exactly the project's
-- next_task_no, and the same statement raises it. A failed insert rolls both back, so no number
-- is ever skipped or used twice.
CREATE TRIGGER task_key_is_next BEFORE INSERT ON task FOR EACH ROW
-- A missing project is left to the foreign key, so it fails as one.
WHEN EXISTS (SELECT 1 FROM project WHERE id = NEW.project_id)
    AND NEW.key IS NOT (
        SELECT key_prefix || '-' || next_task_no FROM project WHERE id = NEW.project_id
    )
BEGIN
    SELECT RAISE(ABORT, 'task key is not the project''s next key');
END;
CREATE TRIGGER task_key_raises_next_no AFTER INSERT ON task FOR EACH ROW BEGIN
    UPDATE project SET next_task_no = next_task_no + 1 WHERE id = NEW.project_id;
END;
-- A key never changes and a task never moves to another project.
CREATE TRIGGER task_key_is_fixed BEFORE UPDATE OF key, project_id ON task FOR EACH ROW
WHEN NEW.key IS NOT OLD.key OR NEW.project_id IS NOT OLD.project_id
BEGIN
    SELECT RAISE(ABORT, 'a task''s key and project never change');
END;

CREATE TABLE task_dependency (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    depends_on_task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (task_id, depends_on_task_id),
    -- Longer cycles are refused by repo::task::add_dependency.
    CHECK (task_id <> depends_on_task_id)
) STRICT;
CREATE INDEX task_dependency_depends_on ON task_dependency (depends_on_task_id);

CREATE TABLE task_note (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK ({{enum task_note.kind}}),
    author_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    body TEXT NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX task_note_task ON task_note (task_id);

CREATE TABLE task_workspace (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    workspace_id TEXT NOT NULL REFERENCES workspace (id),
    branch TEXT NOT NULL,
    base_commit TEXT NOT NULL,
    worktree_mode TEXT NOT NULL CHECK ({{enum task_workspace.worktree_mode}}),
    shared_worktree_path TEXT,
    status TEXT NOT NULL DEFAULT 'pending' CHECK ({{enum task_workspace.status}}),
    merged_at INTEGER,
    merge_commit TEXT,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (task_id, workspace_id)
) STRICT;
CREATE INDEX task_workspace_workspace ON task_workspace (workspace_id);

CREATE TABLE task_workspace_agent (
    id TEXT PRIMARY KEY NOT NULL,
    task_workspace_id TEXT NOT NULL REFERENCES task_workspace (id) ON DELETE CASCADE,
    agent_id TEXT NOT NULL REFERENCES agent (id),
    role TEXT NOT NULL CHECK (role IN ('developer', 'tester', 'reviewer', 'lead')),
    is_lead INTEGER NOT NULL DEFAULT 0 CHECK (is_lead IN (0, 1)),
    worktree_mode TEXT CHECK (worktree_mode IS NULL OR {{enum task_workspace_agent.worktree_mode}}),
    assigned_by_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    unassigned_at INTEGER,
    unassigned_reason TEXT
        CHECK (unassigned_reason IS NULL OR {{enum task_workspace_agent.unassigned_reason}}),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (task_workspace_id, agent_id),
    -- An assignment is closed with both a time and a reason, or open with neither.
    CHECK ((unassigned_at IS NULL) = (unassigned_reason IS NULL))
) STRICT;
CREATE INDEX task_workspace_agent_agent ON task_workspace_agent (agent_id);

CREATE TABLE work_item (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    task_workspace_id TEXT REFERENCES task_workspace (id),
    assignment_id TEXT REFERENCES task_workspace_agent (id) ON DELETE SET NULL,
    kind TEXT NOT NULL CHECK ({{enum work_item.kind}}),
    title TEXT NOT NULL,
    description TEXT,
    status TEXT NOT NULL DEFAULT 'todo' CHECK ({{enum work_item.status}}),
    attempt INTEGER NOT NULL DEFAULT 1 CHECK (attempt >= 1),
    source_check_run_id TEXT REFERENCES check_run (id),
    created_by_agent_id TEXT REFERENCES agent (id),
    result TEXT,
    started_at INTEGER,
    finished_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX work_item_task_status ON work_item (task_id, status);
CREATE INDEX work_item_task_workspace ON work_item (task_workspace_id);
CREATE INDEX work_item_assignment ON work_item (assignment_id);
CREATE INDEX work_item_source_check_run ON work_item (source_check_run_id);

CREATE TABLE work_item_dependency (
    id TEXT PRIMARY KEY NOT NULL,
    work_item_id TEXT NOT NULL REFERENCES work_item (id) ON DELETE CASCADE,
    depends_on_work_item_id TEXT NOT NULL REFERENCES work_item (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (work_item_id, depends_on_work_item_id),
    -- Longer cycles are refused by repo::work_item::add_dependency.
    CHECK (work_item_id <> depends_on_work_item_id)
) STRICT;
CREATE INDEX work_item_dependency_depends_on ON work_item_dependency (depends_on_work_item_id);

CREATE TABLE check_run (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    iteration INTEGER NOT NULL CHECK (iteration >= 1),
    work_item_id TEXT REFERENCES work_item (id) ON DELETE SET NULL,
    kind TEXT NOT NULL CHECK ({{enum check_run.kind}}),
    status TEXT NOT NULL DEFAULT 'pending' CHECK ({{enum check_run.status}}),
    summary TEXT NOT NULL,
    details TEXT,
    criteria_json TEXT
        CHECK (criteria_json IS NULL
            OR (json_valid(criteria_json) AND json_type(criteria_json) = 'array')),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX check_run_task_iteration_kind ON check_run (task_id, iteration, kind);
CREATE INDEX check_run_work_item ON check_run (work_item_id);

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
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX approval_status ON approval (status);
CREATE INDEX approval_project ON approval (project_id);
CREATE INDEX approval_task ON approval (task_id);

{{updated_at_triggers}}
