-- The collaboration prompt template: how agents ask and answer each other, part of every stage's
-- prompt. prompt_template is rebuilt so its kind CHECK takes it (and drops the kinds 0019 retired).
CREATE TABLE prompt_template_new (
    id TEXT PRIMARY KEY NOT NULL,
    project_id TEXT REFERENCES project (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK ({{enum prompt_template.kind}}),
    name TEXT NOT NULL,
    body TEXT NOT NULL,
    is_builtin INTEGER NOT NULL DEFAULT 0 CHECK (is_builtin IN (0, 1)),
    created_at INTEGER NOT NULL DEFAULT ({{now}}),
    updated_at INTEGER NOT NULL DEFAULT ({{now}}),
    archived_at INTEGER
) STRICT;
INSERT INTO prompt_template_new
    SELECT id, project_id, kind, name, body, is_builtin, created_at, updated_at, archived_at
    FROM prompt_template WHERE kind IN ('launch', 'recap') ORDER BY rowid;
DROP TABLE prompt_template;
ALTER TABLE prompt_template_new RENAME TO prompt_template;
CREATE UNIQUE INDEX prompt_template_unique ON prompt_template (ifnull(project_id, ''), kind, name);
CREATE TRIGGER prompt_template_updated_at AFTER UPDATE ON prompt_template FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE prompt_template SET updated_at = max({{now}}, OLD.updated_at + 1) WHERE id = NEW.id;
END;
