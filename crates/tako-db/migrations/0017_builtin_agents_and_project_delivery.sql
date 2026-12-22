-- Built-in agents: the code of the agent Tako ships (lead, writer, analyst, developer, tester,
-- reviewer), whatever you call it. Null for your own agents.
ALTER TABLE agent ADD COLUMN builtin TEXT;
CREATE UNIQUE INDEX agent_builtin ON agent (builtin) WHERE builtin IS NOT NULL;

-- How a new task gets written: the Writer rewrites it, or the Analyst asks about it first.
ALTER TABLE task ADD COLUMN create_mode TEXT NOT NULL DEFAULT 'rewrite'
    CHECK ({{enum task.create_mode}});

-- Delivery is each project's own: a value set for all projects goes to every project that hasn't
-- set its own, and the global rows go. Empty values were Tako's defaults and mean "none".
INSERT INTO setting (id, scope, scope_id, key, value_json)
    SELECT substr(p.id, 1, 10) || substr(hex(randomblob(8)), 1, 16), 'project', p.id, g.key,
           g.value_json
    FROM setting g JOIN project p
    WHERE g.scope = 'global' AND g.value_json <> '""'
      AND g.key IN ('delivery.health_command', 'delivery.release_tag',
                    'delivery.deploy_command', 'delivery.deploy_env', 'delivery.target_branch')
      AND NOT EXISTS (SELECT 1 FROM setting own
                      WHERE own.scope = 'project' AND own.scope_id = p.id AND own.key = g.key);
DELETE FROM setting WHERE scope = 'global'
    AND key IN ('delivery.health_command', 'delivery.release_tag', 'delivery.deploy_command',
                'delivery.deploy_env', 'delivery.target_branch');
