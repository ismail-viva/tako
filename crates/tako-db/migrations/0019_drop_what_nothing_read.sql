-- What nothing read (Ismail's clean-up, 2026-12-22): settings, prompt template kinds, shortcuts
-- with no command behind them, agent fields and permission flags takod never checked, and file
-- claims, which every shared worktree refused. prompt_template.kind's CHECK still lists the old
-- kinds in databases made before this; no row can hold them any more.

DELETE FROM setting WHERE key IN (
    'delivery.max_attempts',
    'sessions.default_mode',
    'sessions.launch_picker',
    'task.default_priority',
    'template.clarification',
    'template.definition_of_done',
    'template.intake',
    'template.review_summary',
    'terminal.bell',
    'terminal.copy_on_select',
    'terminal.cursor',
    'terminal.font',
    'terminal.font_size',
    'terminal.scrollback',
    'transcript.retention_days',
    'transcript.search',
    'ui.agent_click',
    'ui.avatar_photos',
    'ui.avatar_ring',
    'ui.avatar_role_icon',
    'ui.density',
    'ui.inspector',
    'ui.sidebar',
    'ui.sound',
    'usage.currency',
    'usage.monthly_budget',
    'usage.price_table',
    'usage.track_cache',
    'watch.default_view',
    'watch.dim_thinking',
    'watch.fold_lines',
    'watch.follow_live',
    'watch.tabs_position'
);

DELETE FROM prompt_template
    WHERE kind IN ('intake', 'review_summary', 'clarification', 'definition_of_done');

DELETE FROM keybinding WHERE command IN (
    'approval.undo',
    'focus.next',
    'layout.equalize',
    'task.move_stage',
    'theme.twin',
    'usage.open_task'
);

UPDATE agent
SET permissions_json = json_remove(permissions_json, '$.may_merge', '$.may_approve',
    '$.may_assign', '$.may_spawn_agents', '$.may_create_task', '$.allowed_tools')
WHERE permissions_json <> '{}';
ALTER TABLE agent DROP COLUMN reports_to_agent_id;
ALTER TABLE agent DROP COLUMN capabilities_json;

DROP TABLE file_claim;
