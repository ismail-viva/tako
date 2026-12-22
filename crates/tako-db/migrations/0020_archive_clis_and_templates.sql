-- Agent CLIs and prompt templates can be archived: hidden from lists and pickers, still used by
-- whatever already points at them. Set and cleared by takod's `archive.set`.
ALTER TABLE cli_adapter ADD COLUMN archived_at INTEGER;
ALTER TABLE prompt_template ADD COLUMN archived_at INTEGER;
