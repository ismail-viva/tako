-- The transcript screen is gone: Watch mode reads a session in its pane. The keys that opened it,
-- its tool and file filters, and the keys that only worked there go with it, yours to those
-- commands too. The next start seeds the new Watch keys.
DELETE FROM keybinding
WHERE command IN ('session.transcript', 'watch.filter_tool', 'watch.filter_path')
    OR (context = 'watch' AND command = 'session.attach');
DELETE FROM keybinding
WHERE context = 'watch' AND is_builtin = 1 AND (
    (command = 'watch.prev_tab' AND keys IN ('h', 'left'))
    OR (command = 'watch.next_tab' AND keys IN ('l', 'right'))
    OR (command = 'watch.open_file' AND keys = 'o')
    -- x closes a pane, whatever it shows.
    OR (command = 'watch.toggle_view' AND keys = 'x')
);
