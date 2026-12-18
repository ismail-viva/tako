-- One repo can be a workspace in several projects: a path is unique within a project only.
-- Worktrees and branches are named by task key, so projects sharing a repo never collide.
-- SQLite can't drop a column constraint, so the table is rebuilt (migrate runs this with
-- foreign keys off and checks them before commit).
CREATE TABLE workspace_new (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    short_code TEXT NOT NULL,
    color TEXT NOT NULL CHECK (color GLOB '#[0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f][0-9A-Fa-f]'),
    description TEXT NOT NULL,
    path TEXT NOT NULL,
    default_branch TEXT NOT NULL,
    remote_url TEXT,
    status TEXT NOT NULL DEFAULT 'active' CHECK ({{enum workspace.status}}),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    UNIQUE (project_id, short_code),
    UNIQUE (project_id, path)
) STRICT;
INSERT INTO workspace_new SELECT id, project_id, name, short_code, color, description, path,
    default_branch, remote_url, status, created_at, updated_at FROM workspace;
DROP TABLE workspace;
ALTER TABLE workspace_new RENAME TO workspace;
CREATE TRIGGER workspace_updated_at AFTER UPDATE ON workspace FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE workspace SET updated_at = max({{now}}, OLD.updated_at + 1) WHERE id = NEW.id;
END;
