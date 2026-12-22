-- The built-in agents have their own avatars, each drawn in its own colour. An agent still in
-- the colour Tako shipped it with takes the new one; a colour you picked stays.
UPDATE agent
SET color = CASE builtin
    WHEN 'lead' THEN '#FFB01F'
    WHEN 'writer' THEN '#A55CF2'
    WHEN 'analyst' THEN '#43DDF5'
    WHEN 'developer' THEN '#2E93FF'
    WHEN 'tester' THEN '#7FDB35'
    WHEN 'reviewer' THEN '#FF9A2A'
END
WHERE (builtin, color) IN (VALUES
    ('lead', 'indigo'), ('writer', 'violet'), ('analyst', 'teal'),
    ('developer', 'blue'), ('tester', 'coral'), ('reviewer', 'indigo'));
