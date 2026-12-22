-- Drops what the old pipeline and work modes left behind. Nothing has read or moved these since
-- 0010 to 0014:
-- - task.status (lifecycle_state says where a task stands), with its queue index and the trigger
--   that kept the lifecycle in step;
-- - task.engine (always 'workflow' since 0012) and task.plan_approval (a workflow's Human
--   Approval stage asks instead);
-- - task.work_mode_id, task_type.work_mode_code and the work_mode table (task types and
--   workflows cover them).

-- A task with no type yet gets the one its work mode maps to. In a database from before 0006 the
-- built-in types don't exist until the seed runs, which then gives its tasks Feature.
UPDATE task SET task_type_id = (
        SELECT tt.id FROM work_mode wm JOIN task_type tt ON tt.project_id IS NULL
            AND tt.code = CASE wm.code
                WHEN 'ask' THEN 'research'
                WHEN 'review' THEN 'code_review'
                WHEN 'hotfix' THEN 'hotfix'
                ELSE 'feature'
            END
        WHERE wm.id = task.work_mode_id)
    WHERE task_type_id IS NULL;

DROP TRIGGER task_status_lifecycle;
DROP INDEX task_queue;
DROP INDEX task_engine_lifecycle;
-- The scheduler's order: Ready tasks by priority, then queue time.
CREATE INDEX task_queue ON task (lifecycle_state, priority, queued_at);

ALTER TABLE task DROP COLUMN status;
ALTER TABLE task DROP COLUMN engine;
ALTER TABLE task DROP COLUMN plan_approval;
ALTER TABLE task DROP COLUMN work_mode_id;
ALTER TABLE task_type DROP COLUMN work_mode_code;
DROP TABLE work_mode;

-- The template variables {{work_mode.name}} and {{work_mode.instructions}} are gone too, and a
-- template that names an unknown variable doesn't render. Templates that still use them get the
-- text they stood for: the built-in Standard mode, which every new task had. The launch prompt's
-- old "Work mode:" lines become just the instructions.
UPDATE prompt_template SET body = replace(replace(replace(replace(replace(body,
        'Work mode: {{work_mode.name}}' || char(10) || '{{work_mode.instructions}}',
        '{{work_mode.instructions}}'),
        '{{ work_mode.name }}', 'Standard'),
        '{{work_mode.name}}', 'Standard'),
        '{{ work_mode.instructions }}', '{{work_mode.instructions}}'),
        '{{work_mode.instructions}}',
        'Work in small, tested steps. Commit when a work item is done and message the lead when you finish or get stuck.')
    WHERE instr(body, 'work_mode.') > 0;
