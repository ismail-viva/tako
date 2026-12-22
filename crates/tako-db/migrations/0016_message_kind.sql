-- Prompts are messages too: what a session was started for is stored and delivered like any other
-- message, so a restart, a crash or a cleared conversation never loses it. The kind tells the
-- delivery lanes to type a prompt whole.
ALTER TABLE message ADD COLUMN kind TEXT NOT NULL DEFAULT 'message' CHECK ({{enum message.kind}});
