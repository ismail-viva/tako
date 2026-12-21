-- A manual workflow stage (Human Approval, or any stage set to manual) asks you through an
-- approval of type `work` linked to its waiting attempt; deciding the approval (Needs you, the
-- Runs tab or `tako stage approve|reject`) ends the attempt. The old plan, review summary,
-- failure and delivered approvals are no longer made: the workflow's Human Approval stage and the
-- delivery pipeline cover them. Pending ones left from the old pipeline are cancelled, with the
-- blockers its QA raised when a task ran out of fix rounds (the only blockers with no session).

ALTER TABLE approval ADD COLUMN stage_execution_id TEXT
    REFERENCES stage_execution (id) ON DELETE CASCADE;
CREATE INDEX approval_stage_execution ON approval (stage_execution_id);

UPDATE approval SET status = 'cancelled', decided_at = {{now}}
    WHERE status = 'pending'
      AND (type IN ('plan', 'work', 'failure', 'delivered')
           OR (type = 'blocker' AND session_id IS NULL));
