-- What a stage changed, for the task page: the commit the worktree was on when the attempt
-- started and when it ended, and one row per file that differs from the start.
ALTER TABLE stage_execution ADD COLUMN start_commit TEXT;
ALTER TABLE stage_execution ADD COLUMN end_commit TEXT;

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

{{updated_at_triggers}}
