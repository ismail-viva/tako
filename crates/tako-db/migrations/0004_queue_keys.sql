-- Needs you is the one queue: written tasks are reviewed there and the Inbox screen is gone, so
-- its keys go. Usage is a tab of Activity, and `t` goes to the next tab there as on Projects.
-- The old built-in rows go, and the next start seeds the new ones; keys you chose yourself on
-- the other screens stay.
DELETE FROM keybinding WHERE context = 'inbox';

DELETE FROM keybinding
WHERE is_builtin = 1 AND (context, keys, command) IN (VALUES
    ('activity', 't', 'activity.task'),
    ('approval', 'cmd-1', 'approval.pick_option'),
    ('approval', 'cmd-2', 'approval.pick_option'));
