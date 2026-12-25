-- A task's page has three tabs, `v` switches its steps between a line and a graph, and Shift+V
-- turns the graph. The old rows go, and the next start seeds the new ones; keys you chose
-- yourself stay.
DELETE FROM keybinding
WHERE is_builtin = 1 AND context = 'task' AND (keys, command) IN (VALUES
    ('2', 'task.tab'),
    ('3', 'task.tab'),
    ('4', 'task.tab'),
    ('5', 'task.tab'),
    ('v', 'task.turn'));
