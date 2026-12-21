-- Work modes left Tako's settings: task types and workflows cover them. The work_mode table,
-- task.work_mode_id and task_type.work_mode_code stay until a later migration; every new task
-- gets the built-in standard mode. The setting that picked a mode for new tasks is gone, and a
-- stored row of it would no longer validate (config export then import would refuse it).

DELETE FROM setting WHERE key = 'task.default_work_mode';
