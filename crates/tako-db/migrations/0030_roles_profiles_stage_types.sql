-- Workflow version 3, storage:
-- - roles are rows you can add to, not a fixed list: `role`, with the built-in ones, and the role
--   columns of agent, task_workspace_agent and project_role_default refer to it;
-- - your own stage types: `stage_type` (the built-in types stay in tako-core);
-- - an agent has a model per profile: `model` is Balanced, and an empty Economy or Performance
--   model means "the Balanced one";
-- - a task may set its profile (empty: the project's, then the global setting), and a run
--   records the profile it started with.
CREATE TABLE role (
    id TEXT PRIMARY KEY NOT NULL,
    code TEXT NOT NULL UNIQUE CHECK (code GLOB '[a-z]*' AND length(code) <= 32),
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    description TEXT NOT NULL DEFAULT '',
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    sort INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    archived_at INTEGER
) STRICT;
CREATE TRIGGER role_updated_at AFTER UPDATE ON role FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE role SET updated_at = max({{now}}, OLD.updated_at + 1) WHERE id = NEW.id;
END;
INSERT INTO role (id, code, name, description, is_builtin, sort) VALUES
    ('00000000000000000000000R01', 'lead', 'Lead', 'Goes first, owns the approach and speaks for the workspace.', 1, 1),
    ('00000000000000000000000R02', 'planner', 'Planner', 'Plans the work. With no planner on a task, the lead plans.', 1, 2),
    ('00000000000000000000000R03', 'developer', 'Developer', 'Writes the change.', 1, 3),
    ('00000000000000000000000R04', 'tester', 'Tester', 'Checks the change works.', 1, 4),
    ('00000000000000000000000R05', 'reviewer', 'Reviewer', 'Reads the change before it merges.', 1, 5),
    ('00000000000000000000000R06', 'designer', 'Designer', 'Designs screens and flows.', 1, 6),
    ('00000000000000000000000R07', 'custom', 'Other', 'No role in a workflow; the agent''s title says what it does.', 1, 7);

CREATE TABLE stage_type (
    id TEXT PRIMARY KEY NOT NULL,
    code TEXT NOT NULL UNIQUE CHECK (code GLOB '[a-z]*' AND length(code) <= 32),
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    -- What an agent on a stage of this type is told to do.
    guidance TEXT NOT NULL DEFAULT '',
    -- The fields a stage of this type passes on: [{"key", "about", "required"}].
    passes_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(passes_json) AND json_type(passes_json) = 'array'),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    archived_at INTEGER
) STRICT;
CREATE TRIGGER stage_type_updated_at AFTER UPDATE ON stage_type FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE stage_type SET updated_at = max({{now}}, OLD.updated_at + 1) WHERE id = NEW.id;
END;

-- The three tables with a role are rebuilt: SQLite can't swap a CHECK for a reference in place
-- (migrate runs this with foreign keys off and checks them before commit).
CREATE TABLE agent_new (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    code_name TEXT NOT NULL UNIQUE,
    role TEXT NOT NULL REFERENCES role (code) ON UPDATE CASCADE ON DELETE RESTRICT,
    title TEXT,
    icon TEXT,
    color TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK ({{enum agent.status}}),
    rank INTEGER NOT NULL,
    instructions TEXT,
    permissions_json TEXT NOT NULL DEFAULT '{}'
        CHECK (json_valid(permissions_json) AND json_type(permissions_json) = 'object'),
    cli_adapter_id TEXT NOT NULL REFERENCES cli_adapter (id) ON DELETE RESTRICT,
    model TEXT,
    model_economy TEXT,
    model_performance TEXT,
    extra_args TEXT,
    default_worktree_mode TEXT NOT NULL CHECK ({{enum agent.default_worktree_mode}}),
    max_concurrent_sessions INTEGER NOT NULL DEFAULT 3 CHECK (max_concurrent_sessions > 0),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    builtin TEXT
) STRICT;
INSERT INTO agent_new (id, name, code_name, role, title, icon, color, status, rank, instructions,
        permissions_json, cli_adapter_id, model, extra_args, default_worktree_mode,
        max_concurrent_sessions, created_at, updated_at, builtin)
    SELECT id, name, code_name, role, title, icon, color, status, rank, instructions,
        permissions_json, cli_adapter_id, model, extra_args, default_worktree_mode,
        max_concurrent_sessions, created_at, updated_at, builtin
    FROM agent ORDER BY rowid;
DROP TABLE agent;
ALTER TABLE agent_new RENAME TO agent;
CREATE UNIQUE INDEX agent_builtin ON agent (builtin) WHERE builtin IS NOT NULL;
CREATE INDEX agent_role ON agent (role);
CREATE TRIGGER agent_updated_at AFTER UPDATE ON agent FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE agent SET updated_at = max({{now}}, OLD.updated_at + 1) WHERE id = NEW.id;
END;

CREATE TABLE task_workspace_agent_new (
    id TEXT PRIMARY KEY NOT NULL,
    task_workspace_id TEXT NOT NULL REFERENCES task_workspace (id) ON DELETE CASCADE,
    agent_id TEXT NOT NULL REFERENCES agent (id),
    role TEXT NOT NULL REFERENCES role (code) ON UPDATE CASCADE ON DELETE RESTRICT,
    is_lead INTEGER NOT NULL DEFAULT 0 CHECK (is_lead IN (0, 1)),
    worktree_mode TEXT
        CHECK (worktree_mode IS NULL OR {{enum task_workspace_agent.worktree_mode}}),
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
INSERT INTO task_workspace_agent_new
    SELECT id, task_workspace_id, agent_id, role, is_lead, worktree_mode, assigned_by_agent_id,
        unassigned_at, unassigned_reason, created_at, updated_at
    FROM task_workspace_agent ORDER BY rowid;
DROP TABLE task_workspace_agent;
ALTER TABLE task_workspace_agent_new RENAME TO task_workspace_agent;
CREATE INDEX task_workspace_agent_agent ON task_workspace_agent (agent_id);
CREATE TRIGGER task_workspace_agent_updated_at AFTER UPDATE ON task_workspace_agent FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE task_workspace_agent SET updated_at = max({{now}}, OLD.updated_at + 1)
        WHERE id = NEW.id;
END;

CREATE TABLE project_role_default_new (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    workspace_id TEXT REFERENCES workspace (id) ON DELETE CASCADE,
    role TEXT NOT NULL REFERENCES role (code) ON UPDATE CASCADE ON DELETE RESTRICT,
    agent_id TEXT NOT NULL REFERENCES agent (id) ON DELETE RESTRICT,
    sort INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
INSERT INTO project_role_default_new
    SELECT id, project_id, workspace_id, role, agent_id, sort, created_at, updated_at
    FROM project_role_default ORDER BY rowid;
DROP TABLE project_role_default;
ALTER TABLE project_role_default_new RENAME TO project_role_default;
CREATE UNIQUE INDEX project_role_default_unique
    ON project_role_default (project_id, ifnull(workspace_id, ''), role, agent_id);
CREATE TRIGGER project_role_default_updated_at AFTER UPDATE ON project_role_default FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE project_role_default SET updated_at = max({{now}}, OLD.updated_at + 1)
        WHERE id = NEW.id;
END;

ALTER TABLE task ADD COLUMN profile TEXT
    CHECK (profile IS NULL OR profile IN ('economy', 'balanced', 'performance'));
ALTER TABLE execution_run ADD COLUMN profile TEXT NOT NULL DEFAULT 'balanced'
    CHECK (profile IN ('economy', 'balanced', 'performance'));
