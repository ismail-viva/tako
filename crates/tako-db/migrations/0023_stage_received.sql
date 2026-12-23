-- What a stage was handed when it started: the handoff as its agent (or you, for an approval)
-- read it, so the Runs tab can show exactly what each stage received.
ALTER TABLE stage_execution ADD COLUMN received TEXT NOT NULL DEFAULT '';
