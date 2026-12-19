-- Multi-workspace flow (plan step 10.5): which engine drives a task. Every existing task stays on
-- the legacy status pipeline (orchestrator queue, assign, QA, delivery); a task on the workflow
-- engine is run by the scheduler, owns its lifecycle_state directly and leaves status alone.

ALTER TABLE task ADD COLUMN engine TEXT NOT NULL DEFAULT 'legacy'
    CHECK (engine IN ('legacy', 'workflow'));
CREATE INDEX task_engine_lifecycle ON task (engine, lifecycle_state);

-- The status mirror only follows legacy tasks.
DROP TRIGGER task_status_lifecycle;
CREATE TRIGGER task_status_lifecycle AFTER UPDATE OF status ON task FOR EACH ROW
    WHEN NEW.status IS NOT OLD.status AND NEW.engine = 'legacy' BEGIN
    UPDATE task SET
        needs_answer = (NEW.status = 'clarifying'),
        blocked_from_state = CASE WHEN NEW.status = 'blocked' THEN CASE OLD.status
            WHEN 'todo' THEN 'ready'
            WHEN 'planned' THEN 'ready'
            WHEN 'awaiting_approval' THEN 'awaiting_approval'
            ELSE 'in_progress'
        END END,
        lifecycle_state = CASE NEW.status
            WHEN 'backlog' THEN 'inbox'
            WHEN 'clarifying' THEN 'backlog'
            WHEN 'todo' THEN 'ready'
            WHEN 'planned' THEN 'ready'
            WHEN 'in_progress' THEN 'in_progress'
            WHEN 'testing' THEN 'in_progress'
            WHEN 'in_review' THEN 'in_progress'
            WHEN 'merging' THEN 'in_progress'
            WHEN 'awaiting_approval' THEN 'awaiting_approval'
            WHEN 'blocked' THEN 'blocked'
            WHEN 'done' THEN 'done'
            ELSE 'archived'
        END
    WHERE id = NEW.id;
END;
