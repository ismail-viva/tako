-- The workflow editor's keys can be rebound: `workflow` joins the places a keybinding applies.
-- SQLite can't change a CHECK in place, so the table is rebuilt as it is, with the new list.
-- The next start seeds the editor's built-in keys.
CREATE TABLE keybinding_new (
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
INSERT INTO keybinding_new
    SELECT id, context, keys, command, args_json, is_builtin, disabled, created_at, updated_at
    FROM keybinding ORDER BY rowid;
DROP TABLE keybinding;
ALTER TABLE keybinding_new RENAME TO keybinding;
CREATE TRIGGER keybinding_updated_at AFTER UPDATE ON keybinding FOR EACH ROW
    WHEN NEW.updated_at = OLD.updated_at BEGIN
    UPDATE keybinding SET updated_at = max({{now}}, OLD.updated_at + 1)
        WHERE id = NEW.id;
END;
