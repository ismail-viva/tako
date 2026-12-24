-- What the Usage page's models and costs come from: the model behind an entry's tokens, and
-- those tokens by kind (cache_write_long_tokens are the cache writes kept an hour, already in
-- cache_write_tokens). Entries stored before this, and CLIs that don't say, leave them empty.
ALTER TABLE transcript_entry ADD COLUMN model TEXT;
ALTER TABLE transcript_entry ADD COLUMN input_tokens INTEGER
    CHECK (input_tokens IS NULL OR input_tokens >= 0);
ALTER TABLE transcript_entry ADD COLUMN cache_write_tokens INTEGER
    CHECK (cache_write_tokens IS NULL OR cache_write_tokens >= 0);
ALTER TABLE transcript_entry ADD COLUMN cache_write_long_tokens INTEGER
    CHECK (cache_write_long_tokens IS NULL OR cache_write_long_tokens >= 0);
ALTER TABLE transcript_entry ADD COLUMN cache_read_tokens INTEGER
    CHECK (cache_read_tokens IS NULL OR cache_read_tokens >= 0);
ALTER TABLE transcript_entry ADD COLUMN output_tokens INTEGER
    CHECK (output_tokens IS NULL OR output_tokens >= 0);

-- Usage reads a range of time across all sessions.
CREATE INDEX transcript_entry_ts ON transcript_entry (ts);
