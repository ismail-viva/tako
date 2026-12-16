-- Step 7.2: the New task overlay can turn plan approval on or off for one task. NULL leaves it
-- to the work mode's plan_approval, then automation.plan_approval (data model gap, recorded in
-- PROGRESS.md).
ALTER TABLE task ADD COLUMN plan_approval INTEGER CHECK (plan_approval IN (0, 1));
