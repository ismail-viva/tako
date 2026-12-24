-- 0001: the 10 configuration tables (data model "Tables": project, workspace, agent,
-- cli_adapter, project_role_default, work_mode, prompt_template, setting, keybinding, theme).
--
-- Conventions: id is a ULID (text, primary key); created_at and updated_at are unix ms and a
-- trigger keeps updated_at current; bool is int 0 or 1; foreign keys restrict deletes unless the
-- doc says cascade or set null. Each "enum" placeholder (in double braces, naming table.column)
-- is replaced by the CHECK body that tako-core's status::ENUMS generates for that column, so
-- value lists live in one place.

CREATE TABLE cli_adapter (
    id TEXT PRIMARY KEY NOT NULL,
    code TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    launch_cmd TEXT NOT NULL,
    resume_cmd TEXT,
    resume_strategy TEXT NOT NULL CHECK ({{enum cli_adapter.resume_strategy}}),
    resume_pattern TEXT,
    idle_pattern TEXT NOT NULL,
    permission_pattern TEXT,
    clear_pattern TEXT,
    interrupt_keys TEXT,
    transcript_locator TEXT,
    transcript_format TEXT NOT NULL CHECK ({{enum cli_adapter.transcript_format}}),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    -- The capture strategy reads the session id with resume_pattern.
    CHECK (resume_strategy <> 'capture' OR resume_pattern IS NOT NULL)
) STRICT;

CREATE TABLE agent (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    code_name TEXT NOT NULL UNIQUE,
    role TEXT NOT NULL CHECK (role IN ('developer', 'tester', 'reviewer', 'planner', 'designer', 'custom')),
    title TEXT,
    icon TEXT,
    color TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK ({{enum agent.status}}),
    rank INTEGER NOT NULL,
    reports_to_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    capabilities_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(capabilities_json) AND json_type(capabilities_json) = 'array'),
    instructions TEXT,
    permissions_json TEXT NOT NULL DEFAULT '{}'
        CHECK (json_valid(permissions_json) AND json_type(permissions_json) = 'object'),
    cli_adapter_id TEXT NOT NULL REFERENCES cli_adapter (id) ON DELETE RESTRICT,
    model TEXT,
    extra_args TEXT,
    default_worktree_mode TEXT NOT NULL CHECK ({{enum agent.default_worktree_mode}}),
    max_concurrent_sessions INTEGER NOT NULL DEFAULT 3 CHECK (max_concurrent_sessions > 0),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;

CREATE TABLE project (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    key_prefix TEXT NOT NULL UNIQUE,
    description TEXT,
    status TEXT NOT NULL DEFAULT 'backlog' CHECK (status IN ('backlog', 'planned', 'in_progress',
        'completed', 'cancelled')),
    lead_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    next_task_no INTEGER NOT NULL DEFAULT 1 CHECK (next_task_no > 0),
    archived_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;

CREATE TABLE workspace (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    short_code TEXT NOT NULL,
    color TEXT NOT NULL CHECK (color GLOB '#[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]'),
    description TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    default_branch TEXT NOT NULL,
    remote_url TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK ({{enum workspace.status}}),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (project_id, short_code)
) STRICT;

CREATE TABLE project_role_default (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    workspace_id TEXT REFERENCES workspace (id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('planner', 'lead', 'developer', 'tester', 'reviewer')),
    agent_id TEXT NOT NULL REFERENCES agent (id) ON DELETE RESTRICT,
    sort INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
-- A null workspace means any workspace; NULLs never clash in UNIQUE, so index on ''.
CREATE UNIQUE INDEX project_role_default_unique
    ON project_role_default (project_id, ifnull(workspace_id, ''), role, agent_id);

CREATE TABLE work_mode (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT REFERENCES project (id) ON DELETE CASCADE,
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    instructions TEXT NOT NULL,
    work_item_order_json TEXT
        CHECK (work_item_order_json IS NULL
            OR (json_valid(work_item_order_json) AND json_type(work_item_order_json) = 'array')),
    plan_approval INTEGER CHECK (plan_approval IN (0, 1)),
    required_checks_json TEXT
        CHECK (required_checks_json IS NULL
            OR (json_valid(required_checks_json) AND json_type(required_checks_json) = 'array')),
    allow_code_changes INTEGER NOT NULL DEFAULT 1 CHECK (allow_code_changes IN (0, 1)),
    definition_of_done TEXT,
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    archived_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
-- Null project_id is the global row; a project row with the same code overrides it.
CREATE UNIQUE INDEX work_mode_unique ON work_mode (ifnull(project_id, ''), code);

CREATE TABLE prompt_template (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT REFERENCES project (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK ({{enum prompt_template.kind}}),
    name TEXT NOT NULL,
    body TEXT NOT NULL,
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE UNIQUE INDEX prompt_template_unique ON prompt_template (ifnull(project_id, ''), kind, name);

CREATE TABLE setting (
    id TEXT PRIMARY KEY NOT NULL,
    scope TEXT NOT NULL CHECK ({{enum setting.scope}}),
    -- Empty for global, since NULLs don't count in UNIQUE.
    scope_id TEXT NOT NULL,
    key TEXT NOT NULL,
    value_json TEXT NOT NULL CHECK (json_valid(value_json)),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (scope, scope_id, key),
    CHECK ((scope = 'global') = (scope_id = ''))
) STRICT;

CREATE TABLE keybinding (
    id TEXT PRIMARY KEY NOT NULL,
    context TEXT NOT NULL CHECK ({{enum keybinding.context}}),
    keys TEXT NOT NULL,
    command TEXT NOT NULL,
    args_json TEXT CHECK (args_json IS NULL OR json_valid(args_json)),
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    disabled INTEGER NOT NULL DEFAULT 0 CHECK (disabled IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (context, keys)
) STRICT;

CREATE TABLE theme (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    base TEXT NOT NULL CHECK ({{enum theme.base}}),
    tokens_json TEXT NOT NULL
        CHECK (json_valid(tokens_json) AND json_type(tokens_json) = 'object'),
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;

{{updated_at_triggers}}
