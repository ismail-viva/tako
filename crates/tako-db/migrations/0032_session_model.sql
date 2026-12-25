-- The model a session's CLI is started with: picked from its agent's three models by the
-- profile of the task's run when the session is created, and kept for the session's life, so a
-- resume never changes model in the middle of a conversation. Null starts the CLI's own default.
ALTER TABLE agent_session ADD COLUMN model TEXT;

-- Sessions from before this ran on their agent's one model.
UPDATE agent_session SET model = (SELECT a.model FROM agent a WHERE a.id = agent_session.agent_id);
