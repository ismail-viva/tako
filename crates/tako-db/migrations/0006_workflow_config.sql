-- Multi-workspace flow, part 1 (plan step 9.3): task types, versioned workflow definitions,
-- workflow mappings and two more setting scopes (source, task). Built-in task types and the
-- workflow templates are seeded by tako-db's seed module from tako-core, not here.

CREATE TABLE workflow_definition (
    id TEXT PRIMARY KEY NOT NULL,
    scope TEXT NOT NULL CHECK ({{enum workflow_definition.scope}}),
    -- Empty for global, else the project, workspace, source or task id.
    scope_id TEXT NOT NULL,
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    description TEXT NOT NULL DEFAULT '',
    -- The built-in template it was made from, if any.
    template_code TEXT,
    -- The version new runs use; null until the first publish.
    current_version_id TEXT REFERENCES workflow_version (id) ON DELETE SET NULL,
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    archived_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    CHECK ((scope = 'global') = (scope_id = ''))
) STRICT;
CREATE INDEX workflow_definition_scope ON workflow_definition (scope, scope_id);
-- One built-in definition per template.
CREATE UNIQUE INDEX workflow_definition_builtin ON workflow_definition (template_code)
    WHERE is_builtin = 1;

CREATE TABLE workflow_version (
    id TEXT PRIMARY KEY NOT NULL,
    definition_id TEXT NOT NULL REFERENCES workflow_definition (id) ON DELETE CASCADE,
    version INTEGER NOT NULL CHECK (version >= 1),
    status TEXT NOT NULL DEFAULT 'draft' CHECK ({{enum workflow_version.status}}),
    graph_json TEXT NOT NULL
        CHECK (json_valid(graph_json) AND json_type(graph_json) = 'object'),
    published_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (definition_id, version),
    CHECK ((status = 'draft') = (published_at IS NULL))
) STRICT;

-- A published version never changes: only its status may move on (published to retired).
CREATE TRIGGER workflow_version_immutable BEFORE UPDATE ON workflow_version FOR EACH ROW
    WHEN OLD.status <> 'draft' AND (
        NEW.graph_json IS NOT OLD.graph_json
        OR NEW.version IS NOT OLD.version
        OR NEW.definition_id IS NOT OLD.definition_id
        OR NEW.published_at IS NOT OLD.published_at
        OR NEW.status = 'draft'
    ) BEGIN
    SELECT RAISE(ABORT, 'published workflow versions are immutable');
END;

CREATE TABLE task_type (
    id TEXT PRIMARY KEY NOT NULL,
    -- Null for global; a project row with the same code overrides the global one.
    project_id TEXT REFERENCES project (id) ON DELETE CASCADE,
    code TEXT NOT NULL,
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    description TEXT NOT NULL DEFAULT '',
    icon TEXT NOT NULL,
    color TEXT NOT NULL CHECK (color GLOB '#[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]'),
    default_workflow_id TEXT REFERENCES workflow_definition (id) ON DELETE SET NULL,
    required_workspace_ids_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(required_workspace_ids_json)
            AND json_type(required_workspace_ids_json) = 'array'),
    fields_schema_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(fields_schema_json) AND json_type(fields_schema_json) = 'array'),
    -- The work mode it replaced, for the migration's mapping and the export.
    work_mode_code TEXT,
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    archived_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE UNIQUE INDEX task_type_unique ON task_type (ifnull(project_id, ''), code);
CREATE INDEX task_type_default_workflow ON task_type (default_workflow_id);

CREATE TABLE workflow_mapping (
    id TEXT PRIMARY KEY NOT NULL,
    level TEXT NOT NULL CHECK ({{enum workflow_mapping.level}}),
    -- The source, project or workspace id the mapping belongs to.
    scope_id TEXT NOT NULL CHECK (scope_id <> ''),
    task_type_id TEXT NOT NULL REFERENCES task_type (id) ON DELETE CASCADE,
    workflow_definition_id TEXT NOT NULL REFERENCES workflow_definition (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (level, scope_id, task_type_id)
) STRICT;
CREATE INDEX workflow_mapping_type ON workflow_mapping (task_type_id);
CREATE INDEX workflow_mapping_definition ON workflow_mapping (workflow_definition_id);

{{updated_at_triggers}}

-- setting.scope gains source and task: SQLite can't change a CHECK, so the table is rebuilt.
-- The comment in front keeps the generated triggers from giving setting_new one of its
-- own; setting gets its usual one after the rename.
/* rebuild */ CREATE TABLE setting_new (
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
INSERT INTO setting_new SELECT id, scope, scope_id, key, value_json, created_at, updated_at
    FROM setting;
DROP TABLE setting;
ALTER TABLE setting_new RENAME TO setting;
CREATE TRIGGER setting_updated_at AFTER UPDATE ON setting FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE setting SET updated_at = max({{now}}, OLD.updated_at + 1) WHERE id = NEW.id;
END;
