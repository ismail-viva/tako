-- Activity, Usage, Projects, Agents, Settings and opening a folder have keybindings of their own,
-- so the table takes their contexts. SQLite can't change a CHECK: the table is made again.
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

-- `a` only approves and `x` only rejects or removes now, a task's page has three tabs, and Shift+V
-- turns its graph, so some built-in keys moved. The old
-- rows go, and the next start seeds the new ones; keys you chose yourself stay.
DELETE FROM keybinding
WHERE is_builtin = 1 AND (context, keys, command) IN (VALUES
    ('workflow', 'a', 'workflow.add_stage'),
    ('workflow', 'u', 'workflow.duplicate'),
    ('workflow', 'U', 'workflow.duplicate'),
    ('watch', 'a', 'watch.answer'),
    ('watch', 'z a', 'watch.toggle_fold'),
    ('task_list', 'a', 'session.attach'),
    ('task_list', 's', 'session.shell'),
    ('task', 'a', 'session.attach'),
    ('task', 's', 'session.shell'),
    ('task', 'r', 'approval.open'),
    ('task', '2', 'task.tab'),
    ('task', '3', 'task.tab'),
    ('task', '4', 'task.tab'),
    ('task', '5', 'task.tab'),
    ('task', 'v', 'task.turn'),
    ('approval', 'cmd-1', 'approval.pick_option'),
    ('approval', 'cmd-2', 'approval.pick_option'),
    ('terminal', 'a', 'session.attach'),
    ('terminal', 't', 'session.shell'),
    ('terminal', 'x', 'pane.detach'));

{{updated_at_triggers}}
