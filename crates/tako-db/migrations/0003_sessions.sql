-- 0003: the last 10 tables (data model "Tables": agent_session, session_status_change,
-- transcript_entry, terminal_snapshot, message, delivery, file_claim, activity_log,
-- daemon_instance, event_consumer), so all 29 exist, plus the session_id columns 0002 left out.
--
-- Same conventions as 0001 and 0002 (STRICT, ULID text ids, foreign keys the doc gives no rule
-- for are NO ACTION). Choices the data model leaves open:
--
-- * agent_session.seq numbers sessions per assignment; project-level sessions (no assignment)
--   are numbered per project.
-- * transcript_entry bodies are stored zstd-compressed, so FTS5 can't read them from the table:
--   transcript_fts is a contentless index (rowid = transcript_entry.rowid) that
--   repo::transcript::insert fills with the plain summary and body. Entries are append-only;
--   a delete (also by cascade) removes the index row.
-- * delivery: one row per message and recipient.
-- * message.to_ref is set for every target but the user.
-- * activity_log.seq must be above every seq already stored (repo::activity::append takes the
--   next one); it never changes.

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
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    CHECK (closed_reason IS NULL OR closed_at IS NOT NULL)
) STRICT;
-- One live session per assignment and per handle; closed ones keep their rows.
CREATE UNIQUE INDEX agent_session_live_assignment ON agent_session (assignment_id)
    WHERE closed_at IS NULL;
CREATE UNIQUE INDEX agent_session_live_handle ON agent_session (handle) WHERE closed_at IS NULL;
CREATE UNIQUE INDEX agent_session_seq ON agent_session (ifnull(assignment_id, ''), project_id, seq);
CREATE INDEX agent_session_status ON agent_session (status);
CREATE INDEX agent_session_agent ON agent_session (agent_id);
CREATE INDEX agent_session_task ON agent_session (task_id);

-- The three columns 0002 left for this step.
ALTER TABLE task_note ADD COLUMN session_id TEXT REFERENCES agent_session (id) ON DELETE SET NULL;
ALTER TABLE check_run ADD COLUMN session_id TEXT REFERENCES agent_session (id) ON DELETE SET NULL;
ALTER TABLE approval ADD COLUMN session_id TEXT REFERENCES agent_session (id) ON DELETE SET NULL;
CREATE INDEX task_note_session ON task_note (session_id);
CREATE INDEX check_run_session ON check_run (session_id);
CREATE INDEX approval_session ON approval (session_id);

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
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (session_id, seq)
) STRICT;
CREATE INDEX transcript_entry_session_kind_seq ON transcript_entry (session_id, kind, seq);
CREATE VIRTUAL TABLE transcript_fts USING fts5 (
    summary, body, content = '', contentless_delete = 1
);
CREATE TRIGGER transcript_entry_fts_delete AFTER DELETE ON transcript_entry FOR EACH ROW BEGIN
    DELETE FROM transcript_fts WHERE rowid = OLD.rowid;
END;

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

CREATE TABLE file_claim (
    id TEXT PRIMARY KEY NOT NULL,
    task_workspace_id TEXT NOT NULL REFERENCES task_workspace (id) ON DELETE CASCADE,
    session_id TEXT NOT NULL REFERENCES agent_session (id) ON DELETE CASCADE,
    -- e.g. src/auth/**
    path_glob TEXT NOT NULL CHECK (path_glob <> ''),
    note TEXT,
    expires_at INTEGER,
    released_at INTEGER,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
CREATE INDEX file_claim_open ON file_claim (task_workspace_id) WHERE released_at IS NULL;
CREATE INDEX file_claim_session ON file_claim (session_id);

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
