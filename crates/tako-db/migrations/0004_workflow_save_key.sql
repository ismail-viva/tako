-- In the workflow editor Ctrl+Enter saves now and Ctrl+Shift+Enter publishes. The old built-in
-- row goes, and the next start seeds the new ones; keys you chose yourself stay.
DELETE FROM keybinding
WHERE is_builtin = 1 AND context = 'workflow' AND keys = 'cmd-enter'
  AND command = 'workflow.publish';
