-- `<leader> a` clashed with the screens' own `a` (add a project, approve). The next start seeds
-- the archive toggle at `<leader> .`; a row the user changed or turned off stays.
DELETE FROM keybinding
WHERE context = 'global' AND keys = '<leader> a' AND command = 'archive.toggle'
    AND is_builtin = 1 AND disabled = 0;
