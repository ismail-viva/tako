-- Every commit of a task, per workspace, for the task page's Git tab: where the work branch
-- started (its base branch and what that commit was), the commits on it with their files, and
-- the files that aren't committed yet.
ALTER TABLE task_workspace ADD COLUMN base_branch TEXT;
ALTER TABLE task_workspace ADD COLUMN base_subject TEXT;
ALTER TABLE task_workspace ADD COLUMN base_author TEXT;
ALTER TABLE task_workspace ADD COLUMN base_committed_at INTEGER;
-- Commits the base branch has now that the work doesn't.
ALTER TABLE task_workspace ADD COLUMN base_moved INTEGER NOT NULL DEFAULT 0 CHECK (base_moved >= 0);
-- When its commits were last read. NULL: never, so they are due.
ALTER TABLE task_workspace ADD COLUMN commits_read_at INTEGER;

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

{{updated_at_triggers}}
