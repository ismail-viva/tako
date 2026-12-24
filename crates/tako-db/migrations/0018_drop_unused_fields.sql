-- Fields nothing acted on (Ismail approved each, 2026-12-22):
-- - project.status, a label;
-- - workspace.remote_url, stored and never read;
-- - a workspace's own deploy environment (the project's stays, and a deploy command can set one);
-- - the planner role default: it picked who leads, which is what project.lead_agent_id says.

-- A project with no lead keeps the agent that led it: its first planner default.
UPDATE project SET lead_agent_id = (
        SELECT d.agent_id FROM project_role_default d JOIN agent a ON a.id = d.agent_id
        WHERE d.project_id = project.id AND d.role = 'planner' AND d.workspace_id IS NULL
          AND a.status = 'active'
        ORDER BY d.sort, a.rank, a.rowid LIMIT 1)
    WHERE lead_agent_id IS NULL;

-- Rebuilt so its role CHECK no longer takes 'planner'.
CREATE TABLE project_role_default_new (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    workspace_id TEXT REFERENCES workspace (id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('lead', 'developer', 'tester', 'reviewer')),
    agent_id TEXT NOT NULL REFERENCES agent (id) ON DELETE RESTRICT,
    sort INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}})
) STRICT;
INSERT INTO project_role_default_new
    SELECT id, project_id, workspace_id, role, agent_id, sort, created_at, updated_at
    FROM project_role_default WHERE role <> 'planner' ORDER BY rowid;
DROP TABLE project_role_default;
ALTER TABLE project_role_default_new RENAME TO project_role_default;
CREATE UNIQUE INDEX project_role_default_unique
    ON project_role_default (project_id, ifnull(workspace_id, ''), role, agent_id);
CREATE TRIGGER project_role_default_updated_at AFTER UPDATE ON project_role_default FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE project_role_default SET updated_at = max({{now}}, OLD.updated_at + 1)
        WHERE id = NEW.id;
END;

ALTER TABLE project DROP COLUMN status;
ALTER TABLE workspace DROP COLUMN remote_url;
DELETE FROM setting WHERE scope = 'workspace' AND key = 'delivery.deploy_env';
