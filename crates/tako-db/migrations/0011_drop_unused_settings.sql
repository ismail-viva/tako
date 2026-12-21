-- Removed as never read: the seeded message_header prompt template (message headers follow the
-- plan's fixed format) with its template.message_header setting, the expire_minutes setting of
-- the never-used Expire delivery state, and the stored-but-unread flow settings (merge strategy,
-- CI checks, branch pattern, available and preferred agents). Their rows would no longer
-- validate (config export then import would refuse them). The CHECK constraints on
-- prompt_template.kind and delivery.state still list message_header and expired in databases
-- made before this; no row can hold them any more.

DELETE FROM setting WHERE key IN (
    'template.message_header',
    'delivery.expire_minutes',
    'delivery.merge_strategy',
    'delivery.ci_checks',
    'workspace.branch_pattern',
    'workspace.agents_available',
    'workspace.agents_preferred'
);

DELETE FROM prompt_template WHERE kind = 'message_header';

-- A source's auto-start, workspace detection and agent assignment policies were never read.
UPDATE task_source
SET policies_json = json_remove(policies_json, '$.auto_start', '$.detect_workspaces', '$.auto_assign')
WHERE json_type(policies_json, '$.auto_start') IS NOT NULL
   OR json_type(policies_json, '$.detect_workspaces') IS NOT NULL
   OR json_type(policies_json, '$.auto_assign') IS NOT NULL;
