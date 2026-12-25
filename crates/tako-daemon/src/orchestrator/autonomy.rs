//! When Tako asks you about a task: `automation.autonomy`, with the task's own over it. A level
//! is a preset of three gates; every other question (an agent's, a permission, a problem)
//! reaches you at each level.

use anyhow::Result;
use rusqlite::Connection;
use tako_core::status::Autonomy;

/// What waits for you.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Gates {
    /// A written task, before it starts.
    pub(crate) task: bool,
    /// A workspace's plan, before anything is built.
    pub(crate) plan: bool,
    /// The merge.
    pub(crate) merge: bool,
}

impl Gates {
    /// The gates `level` turns on.
    pub(crate) const fn of(level: Autonomy) -> Self {
        let every = matches!(level, Autonomy::EveryStep);
        Self {
            task: every,
            plan: every,
            merge: every || matches!(level, Autonomy::BeforeMerge),
        }
    }
}

/// The level `task` runs at: its own, else its project's.
///
/// # Errors
///
/// A database error, or no such task.
pub(crate) fn level(c: &Connection, task: &str) -> Result<Autonomy> {
    let (own, project): (Option<String>, String) = c.query_row(
        "SELECT autonomy, project_id FROM task WHERE id = ?1",
        [task],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if let Some(level) = own.and_then(|l| l.parse().ok()) {
        return Ok(level);
    }
    let set = super::queue::setting(c, project.parse()?, "automation.autonomy")?;
    Ok(set
        .as_str()
        .and_then(|l| l.parse().ok())
        .unwrap_or(Autonomy::BeforeMerge))
}

/// The gates of `task`.
///
/// # Errors
///
/// As [`level`].
pub(crate) fn gates(c: &Connection, task: &str) -> Result<Gates> {
    Ok(Gates::of(level(c, task)?))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_task_can_ask_more_or_less_than_its_project() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        let t = f.task.to_string();
        let gates = || gates(&c, &t).unwrap();
        assert_eq!(level(&c, &t).unwrap(), Autonomy::BeforeMerge);
        assert!(gates().merge && !gates().task && !gates().plan);
        c.execute("UPDATE task SET autonomy = 'every_step'", [])
            .unwrap();
        assert!(gates().merge && gates().task && gates().plan);
        c.execute("UPDATE task SET autonomy = 'when_stuck'", [])
            .unwrap();
        assert!(!gates().merge && !gates().task && !gates().plan);
    }
}
