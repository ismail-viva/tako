-- Opening a project folder has keys of its own, so the table takes their context. SQLite can't
-- change a CHECK: the table is made again. The next start seeds the new keys.
ALTER TABLE keybinding RENAME TO keybinding_old;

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

INSERT INTO keybinding (id, context, keys, command, args_json, is_builtin, disabled, created_at,
                        updated_at)
SELECT id, context, keys, command, args_json, is_builtin, disabled, created_at, updated_at
FROM keybinding_old;

-- Its trigger goes with it, and is made again below.
DROP TABLE keybinding_old;

{{updated_at_triggers}}
