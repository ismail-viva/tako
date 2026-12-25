-- The whole schema of a new database. Later changes are migrations of their own (0002 on).
--
-- Conventions: id is a ULID (text, primary key); created_at and updated_at are unix ms and a
-- trigger keeps updated_at current; bool is int 0 or 1. Each "enum" placeholder (in double
-- braces, naming table.column) is replaced by the CHECK body that tako-core's status::ENUMS
-- generates for that column, so value lists live in one place.
--
-- A foreign key with no delete rule is NO ACTION: it refuses to delete a parent that still has
-- rows, but checks at the end of the statement, so deleting a project or a task still cascades
-- through rows that point at each other.

-- ---------- Configuration ----------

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
    -- Archived: hidden from lists and pickers, still used by whatever already points at it.
    archived_at INTEGER,
    -- The name of an image in the app's logos folder; null shows the icon Tako draws.
    logo TEXT,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    -- The capture strategy reads the session id with resume_pattern.
    CHECK (resume_strategy <> 'capture' OR resume_pattern IS NOT NULL)
) STRICT;

-- The roles an agent can have: the built-in ones below, and yours.
CREATE TABLE role (
    id TEXT PRIMARY KEY NOT NULL,
    code TEXT NOT NULL UNIQUE CHECK (code GLOB '[a-z]*' AND length(code) <= 32),
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    description TEXT NOT NULL DEFAULT '',
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    sort INTEGER NOT NULL DEFAULT 0,
    archived_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
INSERT INTO role (id, code, name, description, is_builtin, sort) VALUES
    ('00000000000000000000000R01', 'lead', 'Lead', 'Goes first, owns the approach and speaks for the workspace.', 1, 1),
    ('00000000000000000000000R02', 'planner', 'Planner', 'Plans the work. With no planner on a task, the lead plans.', 1, 2),
    ('00000000000000000000000R03', 'developer', 'Developer', 'Writes the change.', 1, 3),
    ('00000000000000000000000R04', 'tester', 'Tester', 'Checks the change works.', 1, 4),
    ('00000000000000000000000R05', 'reviewer', 'Reviewer', 'Reads the change before it merges.', 1, 5),
    ('00000000000000000000000R06', 'designer', 'Designer', 'Designs screens and flows.', 1, 6),
    ('00000000000000000000000R07', 'custom', 'Other', 'No role in a workflow; the agent''s title says what it does.', 1, 7);

CREATE TABLE agent (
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
    -- The model of the Balanced profile; an empty Economy or Performance one means the same.
    model TEXT,
    model_economy TEXT,
    model_performance TEXT,
    extra_args TEXT,
    default_worktree_mode TEXT NOT NULL CHECK ({{enum agent.default_worktree_mode}}),
    max_concurrent_sessions INTEGER NOT NULL DEFAULT 3 CHECK (max_concurrent_sessions > 0),
    -- The code of the agent Tako ships (lead, writer...), whatever you call it; null for yours.
    builtin TEXT,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE UNIQUE INDEX agent_builtin ON agent (builtin) WHERE builtin IS NOT NULL;
CREATE INDEX agent_role ON agent (role);

CREATE TABLE project (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    key_prefix TEXT NOT NULL UNIQUE,
    description TEXT,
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
    path TEXT NOT NULL,
    default_branch TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'active' CHECK ({{enum workspace.status}}),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (project_id, short_code),
    UNIQUE (project_id, path)
) STRICT;

CREATE TABLE project_role_default (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    workspace_id TEXT REFERENCES workspace (id) ON DELETE CASCADE,
    role TEXT NOT NULL REFERENCES role (code) ON UPDATE CASCADE ON DELETE RESTRICT,
    agent_id TEXT NOT NULL REFERENCES agent (id) ON DELETE RESTRICT,
    sort INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
-- A null workspace means any workspace; NULLs never clash in UNIQUE, so index on ''.
CREATE UNIQUE INDEX project_role_default_unique
    ON project_role_default (project_id, ifnull(workspace_id, ''), role, agent_id);

CREATE TABLE prompt_template (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT REFERENCES project (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK ({{enum prompt_template.kind}}),
    name TEXT NOT NULL,
    body TEXT NOT NULL,
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    archived_at INTEGER,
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

-- Keys are unique per place for Tako's rows and for yours separately, so your row can take the
-- keys of a built-in that is turned off (the built-in stays, for Reset). Two rows that are both
-- on never share keys: takod refuses that when it writes.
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
    UNIQUE (context, keys, is_builtin)
) STRICT;

CREATE TABLE theme (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL UNIQUE,
    base TEXT NOT NULL CHECK ({{enum theme.base}}),
    tokens_json TEXT NOT NULL CHECK (json_valid(tokens_json) AND json_type(tokens_json) = 'object'),
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;

-- ---------- Workflows and task types ----------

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
    graph_json TEXT NOT NULL CHECK (json_valid(graph_json) AND json_type(graph_json) = 'object'),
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

-- Your own stage types (the built-in ones are in tako-core).
CREATE TABLE stage_type (
    id TEXT PRIMARY KEY NOT NULL,
    code TEXT NOT NULL UNIQUE CHECK (code GLOB '[a-z]*' AND length(code) <= 32),
    name TEXT NOT NULL CHECK (trim(name) <> ''),
    -- What an agent on a stage of this type is told to do.
    guidance TEXT NOT NULL DEFAULT '',
    -- The fields a stage of this type passes on: [{key, about, required}].
    passes_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(passes_json) AND json_type(passes_json) = 'array'),
    archived_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;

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

-- ---------- Tasks ----------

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
-- One manual source per project, made with it and sharing its id.
CREATE UNIQUE INDEX task_source_manual ON task_source (project_id) WHERE kind = 'manual';
CREATE TRIGGER project_manual_source AFTER INSERT ON project FOR EACH ROW BEGIN
    INSERT INTO task_source (id, project_id, kind, name) VALUES (NEW.id, NEW.id, 'manual', 'Manual');
END;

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
    blocked_reason TEXT,
    priority INTEGER NOT NULL DEFAULT 2 CHECK (priority BETWEEN 0 AND 4),
    lead_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    branch_name TEXT NOT NULL,
    iteration INTEGER NOT NULL DEFAULT 1 CHECK (iteration >= 1),
    parent_task_id TEXT REFERENCES task (id) ON DELETE SET NULL,
    created_by_agent_id TEXT REFERENCES agent (id) ON DELETE SET NULL,
    queued_at INTEGER,
    due_at INTEGER,
    started_at INTEGER,
    completed_at INTEGER,
    task_type_id TEXT REFERENCES task_type (id) ON DELETE SET NULL,
    source_id TEXT REFERENCES task_source (id) ON DELETE SET NULL,
    lifecycle_state TEXT NOT NULL DEFAULT 'inbox' CHECK ({{enum task.lifecycle_state}}),
    blocked_from_state TEXT CHECK ({{enum task.blocked_from_state}}),
    -- The Backlog "Needs answer" badge.
    needs_answer INTEGER NOT NULL DEFAULT 0 CHECK (needs_answer IN (0, 1)),
    -- Percent of required stages done across the task's workspace tracks.
    progress INTEGER NOT NULL DEFAULT 0 CHECK (progress BETWEEN 0 AND 100),
    labels_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(labels_json) AND json_type(labels_json) = 'array'),
    -- Values for the task type's custom fields.
    fields_json TEXT NOT NULL DEFAULT '{}'
        CHECK (json_valid(fields_json) AND json_type(fields_json) = 'object'),
    -- How it gets written: the Writer rewrites it, or the Analyst asks about it first.
    create_mode TEXT NOT NULL DEFAULT 'rewrite' CHECK ({{enum task.create_mode}}),
    -- Null: the project's, then the global setting.
    profile TEXT CHECK (profile IS NULL OR profile IN ('economy', 'balanced', 'performance')),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    CHECK (parent_task_id IS NULL OR parent_task_id <> id)
) STRICT;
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
CREATE INDEX task_by_lifecycle ON task (project_id, lifecycle_state, priority);
CREATE INDEX task_by_type ON task (task_type_id);
CREATE INDEX task_by_source ON task (source_id);
-- The scheduler's order: Ready tasks by priority, then queue time.
CREATE INDEX task_queue ON task (lifecycle_state, priority, queued_at);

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
    -- The tako-core lifecycle event.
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
    session_id TEXT REFERENCES agent_session (id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX task_note_task ON task_note (task_id);
CREATE INDEX task_note_session ON task_note (session_id);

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
    workflow_override_id TEXT REFERENCES workflow_definition (id) ON DELETE SET NULL,
    depends_on_task_workspace_id TEXT REFERENCES task_workspace (id) ON DELETE SET NULL,
    target_branch TEXT,
    recommended_by TEXT CHECK ({{enum task_workspace.recommended_by}}),
    -- Where the work branch started: its base branch and what that commit was.
    base_branch TEXT,
    base_subject TEXT,
    base_author TEXT,
    base_committed_at INTEGER,
    -- Commits the base branch has now that the work doesn't.
    base_moved INTEGER NOT NULL DEFAULT 0 CHECK (base_moved >= 0),
    -- When its commits were last read. Null: never, so they are due.
    commits_read_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (task_id, workspace_id)
) STRICT;
CREATE INDEX task_workspace_workspace ON task_workspace (workspace_id);
CREATE INDEX task_workspace_depends_on ON task_workspace (depends_on_task_workspace_id);
CREATE INDEX task_workspace_workflow_override ON task_workspace (workflow_override_id);

CREATE TABLE task_workspace_agent (
    id TEXT PRIMARY KEY NOT NULL,
    task_workspace_id TEXT NOT NULL REFERENCES task_workspace (id) ON DELETE CASCADE,
    agent_id TEXT NOT NULL REFERENCES agent (id),
    role TEXT NOT NULL REFERENCES role (code) ON UPDATE CASCADE ON DELETE RESTRICT,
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

-- ---------- Sessions ----------

CREATE TABLE agent_session (
    id TEXT PRIMARY KEY NOT NULL,
    -- Null only for project-level sessions such as the planner.
    assignment_id TEXT REFERENCES task_workspace_agent (id),
    project_id TEXT NOT NULL REFERENCES project (id),
    agent_id TEXT NOT NULL REFERENCES agent (id),
    task_id TEXT REFERENCES task (id),
    task_workspace_id TEXT REFERENCES task_workspace (id),
    -- Tab #1, #2.
    seq INTEGER NOT NULL CHECK (seq >= 1),
    -- e.g. nova@SHOP-42.be
    handle TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'starting' CHECK ({{enum agent_session.status}}),
    stop_reason TEXT CHECK (stop_reason IS NULL OR {{enum agent_session.stop_reason}}),
    worktree_mode TEXT NOT NULL CHECK ({{enum agent_session.worktree_mode}}),
    worktree_path TEXT NOT NULL,
    branch TEXT NOT NULL,
    pid INTEGER CHECK (pid IS NULL OR pid > 0),
    cols INTEGER CHECK (cols IS NULL OR cols > 0),
    rows INTEGER CHECK (rows IS NULL OR rows > 0),
    resume_token TEXT,
    transcript_path TEXT,
    transcript_offset INTEGER NOT NULL DEFAULT 0 CHECK (transcript_offset >= 0),
    -- sha-256 of TAKO_TOKEN, as hex.
    token_hash TEXT NOT NULL,
    last_output_at INTEGER,
    last_heartbeat_at INTEGER,
    last_attached_at INTEGER,
    started_at INTEGER,
    stopped_at INTEGER,
    completed_at INTEGER,
    closed_at INTEGER,
    closed_reason TEXT CHECK (closed_reason IS NULL OR {{enum agent_session.closed_reason}}),
    -- The model its CLI is started with, picked when the session is created and kept for its
    -- life. Null starts the CLI's own default.
    model TEXT,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    CHECK (closed_reason IS NULL OR closed_at IS NOT NULL)
) STRICT;
-- One live session per assignment, per handle, and per task + workspace + agent; closed ones
-- keep their rows. Project-level sessions (no assignment) are numbered per project.
CREATE UNIQUE INDEX agent_session_live_assignment ON agent_session (assignment_id)
    WHERE closed_at IS NULL;
CREATE UNIQUE INDEX agent_session_live_handle ON agent_session (handle) WHERE closed_at IS NULL;
CREATE UNIQUE INDEX agent_session_seq ON agent_session (ifnull(assignment_id, ''), project_id, seq);
CREATE INDEX agent_session_status ON agent_session (status);
CREATE INDEX agent_session_agent ON agent_session (agent_id);
CREATE INDEX agent_session_task ON agent_session (task_id);
CREATE UNIQUE INDEX agent_session_live_scope
    ON agent_session (task_id, task_workspace_id, agent_id)
    WHERE closed_at IS NULL AND task_workspace_id IS NOT NULL;

CREATE TABLE session_status_change (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES agent_session (id) ON DELETE CASCADE,
    from_status TEXT CHECK (from_status IS NULL OR {{enum session_status_change.from_status}}),
    to_status TEXT NOT NULL CHECK ({{enum session_status_change.to_status}}),
    -- e.g. shutdown, idle_pattern, tako done
    reason TEXT,
    actor_type TEXT NOT NULL CHECK ({{enum session_status_change.actor_type}}),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX session_status_change_session ON session_status_change (session_id);

CREATE TABLE transcript_entry (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES agent_session (id) ON DELETE CASCADE,
    seq INTEGER NOT NULL CHECK (seq >= 0),
    -- Time in the CLI, unix ms.
    ts INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK ({{enum transcript_entry.kind}}),
    summary TEXT NOT NULL,
    body_zstd BLOB,
    tool_name TEXT,
    file_path TEXT,
    tokens INTEGER CHECK (tokens IS NULL OR tokens >= 0),
    -- The model behind the entry's tokens, and those tokens by kind
    -- (cache_write_long_tokens are the cache writes kept an hour, already in cache_write_tokens).
    -- CLIs that don't say leave them empty.
    model TEXT,
    input_tokens INTEGER CHECK (input_tokens IS NULL OR input_tokens >= 0),
    cache_write_tokens INTEGER CHECK (cache_write_tokens IS NULL OR cache_write_tokens >= 0),
    cache_write_long_tokens INTEGER
        CHECK (cache_write_long_tokens IS NULL OR cache_write_long_tokens >= 0),
    cache_read_tokens INTEGER CHECK (cache_read_tokens IS NULL OR cache_read_tokens >= 0),
    output_tokens INTEGER CHECK (output_tokens IS NULL OR output_tokens >= 0),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (session_id, seq)
) STRICT;
CREATE INDEX transcript_entry_session_kind_seq ON transcript_entry (session_id, kind, seq);
-- Bodies are stored zstd-compressed, so FTS5 can't read them from the table: a contentless index
-- (rowid = transcript_entry.rowid) that repo::transcript::insert fills with the plain summary and
-- body.
CREATE VIRTUAL TABLE transcript_fts USING fts5 (
    summary, body, content = '', contentless_delete = 1
);
CREATE TRIGGER transcript_entry_fts_delete AFTER DELETE ON transcript_entry FOR EACH ROW BEGIN
    DELETE FROM transcript_fts WHERE rowid = OLD.rowid;
END;
CREATE INDEX transcript_entry_ts ON transcript_entry (ts);

CREATE TABLE terminal_snapshot (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL UNIQUE REFERENCES agent_session (id) ON DELETE CASCADE,
    cols INTEGER NOT NULL CHECK (cols > 0),
    rows INTEGER NOT NULL CHECK (rows > 0),
    -- Grid and scrollback, zstd-compressed.
    grid_zstd BLOB NOT NULL,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;

CREATE TABLE message (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id),
    -- Context.
    task_id TEXT REFERENCES task (id),
    -- Null means you.
    from_session_id TEXT REFERENCES agent_session (id) ON DELETE SET NULL,
    to_kind TEXT NOT NULL CHECK ({{enum message.to_kind}}),
    -- Code name, task key or workspace code.
    to_ref TEXT,
    priority TEXT NOT NULL DEFAULT 'normal' CHECK ({{enum message.priority}}),
    body TEXT NOT NULL,
    reply_to_id TEXT REFERENCES message (id),
    -- A prompt is stored and delivered like any message, and typed whole.
    kind TEXT NOT NULL DEFAULT 'message' CHECK ({{enum message.kind}}),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    CHECK ((to_kind = 'user') = (to_ref IS NULL)),
    CHECK (reply_to_id IS NULL OR reply_to_id <> id)
) STRICT;
CREATE INDEX message_project ON message (project_id, created_at);
CREATE INDEX message_task ON message (task_id);
CREATE INDEX message_from_session ON message (from_session_id);
CREATE INDEX message_reply_to ON message (reply_to_id);

CREATE TABLE delivery (
    id TEXT PRIMARY KEY NOT NULL,
    message_id TEXT NOT NULL REFERENCES message (id) ON DELETE CASCADE,
    -- Null means your Inbox.
    recipient_session_id TEXT REFERENCES agent_session (id),
    state TEXT NOT NULL DEFAULT 'queued' CHECK ({{enum delivery.state}}),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    delivered_at INTEGER,
    read_at INTEGER,
    error TEXT,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX delivery_recipient_state_created
    ON delivery (recipient_session_id, state, created_at);
CREATE UNIQUE INDEX delivery_message_recipient
    ON delivery (message_id, ifnull(recipient_session_id, ''));

-- ---------- Runs ----------

CREATE TABLE execution_run (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    -- 1, 2, 3... per task; a new run only when you re-run or request changes.
    run_no INTEGER NOT NULL CHECK (run_no >= 1),
    status TEXT NOT NULL DEFAULT 'running' CHECK ({{enum execution_run.status}}),
    reason TEXT,
    started_at INTEGER,
    finished_at INTEGER,
    -- The profile it started with.
    profile TEXT NOT NULL DEFAULT 'balanced'
        CHECK (profile IN ('economy', 'balanced', 'performance')),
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
    workspace_execution_id TEXT NOT NULL REFERENCES workspace_execution (id) ON DELETE CASCADE,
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
    -- The handoff as its agent (or you, for an approval) read it.
    received TEXT NOT NULL DEFAULT '',
    -- The commit the worktree was on when the attempt started and when it ended.
    start_commit TEXT,
    end_commit TEXT,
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

-- One row per file an attempt changed.
CREATE TABLE stage_file (
    id TEXT PRIMARY KEY NOT NULL,
    stage_execution_id TEXT NOT NULL REFERENCES stage_execution (id) ON DELETE CASCADE,
    -- From the top of the workspace's repo, with `/`.
    path TEXT NOT NULL CHECK (path <> ''),
    kind TEXT NOT NULL CHECK ({{enum stage_file.kind}}),
    -- Lines added and removed. Both NULL for a binary file.
    added INTEGER CHECK (added >= 0),
    removed INTEGER CHECK (removed >= 0),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (stage_execution_id, path)
) STRICT;

-- Every commit of a task, per workspace.
CREATE TABLE task_commit (
    id TEXT PRIMARY KEY NOT NULL,
    task_workspace_id TEXT NOT NULL REFERENCES task_workspace (id) ON DELETE CASCADE,
    -- The attempt that was running when it was made.
    stage_execution_id TEXT REFERENCES stage_execution (id) ON DELETE SET NULL,
    sha TEXT NOT NULL CHECK (sha <> ''),
    -- Its parents, first one first, with a space between.
    parents TEXT NOT NULL,
    subject TEXT NOT NULL,
    body TEXT NOT NULL,
    author TEXT NOT NULL,
    committed_at INTEGER NOT NULL,
    -- When it was found gone from the branch (amended, rebased or reset away).
    dropped_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (task_workspace_id, sha)
) STRICT;
CREATE INDEX task_commit_stage ON task_commit (stage_execution_id);

CREATE TABLE commit_file (
    id TEXT PRIMARY KEY NOT NULL,
    task_commit_id TEXT NOT NULL REFERENCES task_commit (id) ON DELETE CASCADE,
    -- From the top of the workspace's repo, with `/`.
    path TEXT NOT NULL CHECK (path <> ''),
    kind TEXT NOT NULL CHECK ({{enum commit_file.kind}}),
    -- Lines added and removed. Both NULL for a binary file.
    added INTEGER CHECK (added >= 0),
    removed INTEGER CHECK (removed >= 0),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (task_commit_id, path)
) STRICT;

-- The files of a task workspace that aren't committed yet.
CREATE TABLE uncommitted_file (
    id TEXT PRIMARY KEY NOT NULL,
    task_workspace_id TEXT NOT NULL REFERENCES task_workspace (id) ON DELETE CASCADE,
    path TEXT NOT NULL CHECK (path <> ''),
    kind TEXT NOT NULL CHECK ({{enum uncommitted_file.kind}}),
    added INTEGER CHECK (added >= 0),
    removed INTEGER CHECK (removed >= 0),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (task_workspace_id, path)
) STRICT;

CREATE TABLE check_run (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES task (id) ON DELETE CASCADE,
    iteration INTEGER NOT NULL CHECK (iteration >= 1),
    kind TEXT NOT NULL CHECK ({{enum check_run.kind}}),
    status TEXT NOT NULL DEFAULT 'pending' CHECK ({{enum check_run.status}}),
    summary TEXT NOT NULL,
    details TEXT,
    criteria_json TEXT
        CHECK (criteria_json IS NULL
            OR (json_valid(criteria_json) AND json_type(criteria_json) = 'array')),
    session_id TEXT REFERENCES agent_session (id) ON DELETE SET NULL,
    stage_execution_id TEXT REFERENCES stage_execution (id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX check_run_task_iteration_kind ON check_run (task_id, iteration, kind);
CREATE INDEX check_run_session ON check_run (session_id);
CREATE INDEX check_run_stage_execution ON check_run (stage_execution_id);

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
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX approval_status ON approval (status);
CREATE INDEX approval_project ON approval (project_id);
CREATE INDEX approval_task ON approval (task_id);
CREATE INDEX approval_session ON approval (session_id);
CREATE INDEX approval_stage_execution ON approval (stage_execution_id);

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

-- ---------- The daemon ----------

CREATE TABLE activity_log (
    id TEXT PRIMARY KEY NOT NULL,
    -- Event order for consumers.
    seq INTEGER NOT NULL UNIQUE CHECK (seq >= 1),
    -- Null for global events.
    project_id TEXT REFERENCES project (id),
    entity_type TEXT NOT NULL CHECK ({{enum activity_log.entity_type}}),
    entity_id TEXT NOT NULL,
    actor_type TEXT NOT NULL CHECK ({{enum activity_log.actor_type}}),
    actor_id TEXT,
    -- e.g. task.status_changed, session.started
    action TEXT NOT NULL CHECK (action <> ''),
    -- Before and after values.
    data_json TEXT CHECK (data_json IS NULL OR json_valid(data_json)),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX activity_log_entity ON activity_log (entity_type, entity_id, created_at);
CREATE INDEX activity_log_project ON activity_log (project_id, created_at);
CREATE TRIGGER activity_log_seq_increases BEFORE INSERT ON activity_log FOR EACH ROW
WHEN NEW.seq <= (SELECT ifnull(max(seq), 0) FROM activity_log)
BEGIN
    SELECT RAISE(ABORT, 'activity_log seq must increase');
END;
CREATE TRIGGER activity_log_seq_is_fixed BEFORE UPDATE OF seq ON activity_log FOR EACH ROW
WHEN NEW.seq IS NOT OLD.seq
BEGIN
    SELECT RAISE(ABORT, 'activity_log seq never changes');
END;

CREATE TABLE daemon_instance (
    id TEXT PRIMARY KEY NOT NULL,
    hostname TEXT NOT NULL,
    pid INTEGER NOT NULL CHECK (pid > 0),
    version TEXT NOT NULL,
    socket_path TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    -- Every 5 s.
    last_heartbeat_at INTEGER NOT NULL,
    stopped_at INTEGER,
    clean_shutdown INTEGER NOT NULL DEFAULT 0 CHECK (clean_shutdown IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;

CREATE TABLE event_consumer (
    id TEXT PRIMARY KEY NOT NULL,
    -- e.g. orchestrator.qa, notifier
    name TEXT NOT NULL UNIQUE CHECK (name <> ''),
    -- Last activity_log.seq handled.
    last_seq INTEGER NOT NULL DEFAULT 0 CHECK (last_seq >= 0),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;

{{updated_at_triggers}}
