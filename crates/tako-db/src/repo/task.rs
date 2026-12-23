//! `task` and the tables that hang off it: `task_dependency`, `task_note`, `task_workspace` and
//! `task_workspace_agent` (an assignment).
//!
//! Insert tasks with [`insert`], which gives each one its project's next key, and dependencies
//! with [`add_dependency`], which refuses cycles. The schema backs both: a trigger refuses a task
//! whose key isn't its project's next one, and a `CHECK` refuses a task depending on itself.

use rusqlite::Connection;
use tako_core::ids::{
    AgentId, AssignmentId, CommitFileId, ProjectId, SessionId, StageExecutionId, TaskCommitId,
    TaskDependencyId, TaskId, TaskNoteId, TaskWorkspaceId, UncommittedFileId, WorkspaceId,
};
use tako_core::status::{
    AssignmentRole, FileChangeKind, TaskNoteKind, TaskWorkspaceStatus, UnassignedReason,
    WorktreeMode,
};
use tako_core::{KeyPrefix, TaskKey, UnixMs};

use super::{Record, Row, closes_cycle, parsed, table_row, write};
use crate::DbError;

table_row! {
    /// One task: what you asked for and where its work stands.
    Task = "task", id TaskId {
        /// Owning project (deleted with it).
        project_id: ProjectId,
        /// Unique, gap-free per project, e.g. `SHOP-42`. Set by [`insert`]; never changes.
        key: TaskKey,
        /// Title.
        title: String,
        /// Your words.
        description: Option<String>,
        /// Why the task exists and the outcome it should reach.
        goal: Option<String>,
        /// What is in and out, written by the planner.
        scope: Option<String>,
        /// Markdown checklist of testable conditions.
        acceptance_criteria: Option<String>,
        /// Markdown checklist for approval.
        definition_of_done: Option<String>,
        /// Risks found at intake or during work.
        risks: Option<String>,
        /// Why it is blocked.
        blocked_reason: Option<String>,
        /// 0 urgent to 4 low.
        priority: u32,
        /// Coordinates and submits for approval (set null).
        lead_agent_id: Option<AgentId>,
        /// The branch name, the same in every workspace.
        branch_name: String,
        /// QA cycle, from 1.
        iteration: u32,
        /// Parent task (set null).
        parent_task_id: Option<TaskId>,
        /// The agent that created it; `None` means you (set null).
        created_by_agent_id: Option<AgentId>,
        /// When it joined the queue.
        queued_at: Option<UnixMs>,
        /// When it is due.
        due_at: Option<UnixMs>,
        /// When its first session started.
        started_at: Option<UnixMs>,
        /// When it was done or cancelled.
        completed_at: Option<UnixMs>,
    }
}

table_row! {
    /// A task that waits until another is done (both cascade).
    TaskDependency = "task_dependency", id TaskDependencyId {
        /// The task that waits.
        task_id: TaskId,
        /// The task it waits on.
        depends_on_task_id: TaskId,
    }
}

table_row! {
    /// A note, decision or piece of feedback on a task (deleted with it).
    TaskNote = "task_note", id TaskNoteId {
        /// The task.
        task_id: TaskId,
        /// What the note records.
        kind: TaskNoteKind,
        /// The agent that wrote it; `None` means you (set null).
        author_agent_id: Option<AgentId>,
        /// Markdown.
        body: String,
        /// Pinned notes go into new sessions' recap.
        pinned: bool,
        /// The session that wrote it (set null when the session goes).
        session_id: Option<SessionId>,
    }
}

table_row! {
    /// A task's work in one workspace (deleted with the task).
    TaskWorkspace = "task_workspace", id TaskWorkspaceId {
        /// The task; unique with the workspace.
        task_id: TaskId,
        /// The workspace (restrict).
        workspace_id: WorkspaceId,
        /// Branch, by default the task's branch name.
        branch: String,
        /// Commit the work started from.
        base_commit: String,
        /// Default worktree mode for its assignments.
        worktree_mode: WorktreeMode,
        /// The shared worktree, for shared and shared-aware modes.
        shared_worktree_path: Option<String>,
        /// Where the work stands.
        status: TaskWorkspaceStatus,
        /// When it merged.
        merged_at: Option<UnixMs>,
        /// The merge commit.
        merge_commit: Option<String>,
    }
}

table_row! {
    /// A commit on a task's branch in one workspace (deleted with the task workspace).
    TaskCommit = "task_commit", id TaskCommitId {
        /// The task workspace; unique with the sha.
        task_workspace_id: TaskWorkspaceId,
        /// The attempt that was running when it was made (set null).
        stage_execution_id: Option<StageExecutionId>,
        /// Its hash.
        sha: String,
        /// Its parents, first one first, with a space between.
        parents: String,
        /// The first line of its message.
        subject: String,
        /// The rest of its message, Markdown.
        body: String,
        /// Who wrote it, as git has it.
        author: String,
        /// When it was made.
        committed_at: UnixMs,
        /// When it was found gone from the branch.
        dropped_at: Option<UnixMs>,
    }
}

table_row! {
    /// One file a commit changed, against its first parent.
    CommitFile = "commit_file", id CommitFileId {
        /// The commit (cascade).
        task_commit_id: TaskCommitId,
        /// From the top of the repo, with `/`.
        path: String,
        /// Added, modified or deleted.
        kind: FileChangeKind,
        /// Lines added (none for a binary file).
        added: Option<u32>,
        /// Lines removed (none for a binary file).
        removed: Option<u32>,
    }
}

table_row! {
    /// One file changed in a task's worktree that isn't committed yet.
    UncommittedFile = "uncommitted_file", id UncommittedFileId {
        /// The task workspace (cascade).
        task_workspace_id: TaskWorkspaceId,
        /// From the top of the repo, with `/`.
        path: String,
        /// Added, modified or deleted.
        kind: FileChangeKind,
        /// Lines added (none for a binary file).
        added: Option<u32>,
        /// Lines removed (none for a binary file).
        removed: Option<u32>,
    }
}

table_row! {
    /// An agent assigned to a task in one workspace (`task_workspace_agent`, deleted with its
    /// task workspace). Closed by setting `unassigned_at` and `unassigned_reason` together, never
    /// deleted.
    Assignment = "task_workspace_agent", id AssignmentId {
        /// The task workspace; unique with the agent.
        task_workspace_id: TaskWorkspaceId,
        /// The agent (restrict).
        agent_id: AgentId,
        /// The agent's role on this task.
        role: AssignmentRole,
        /// Lead for this workspace.
        is_lead: bool,
        /// `None` inherits the task workspace's mode, then the agent's default.
        worktree_mode: Option<WorktreeMode>,
        /// The agent that assigned it; `None` means you or the orchestrator (set null).
        assigned_by_agent_id: Option<AgentId>,
        /// When the assignment closed.
        unassigned_at: Option<UnixMs>,
        /// Why it closed.
        unassigned_reason: Option<UnassignedReason>,
    }
}

/// The key the project's next task gets, e.g. `SHOP-7`.
///
/// # Errors
///
/// [`DbError::NotFound`] when there is no such project.
pub fn next_key(conn: &Connection, project_id: ProjectId) -> Result<TaskKey, DbError> {
    let found = conn.query_row(
        "SELECT key_prefix, next_task_no FROM project WHERE id = ?1",
        [project_id.to_string()],
        |row| Ok((parsed::<KeyPrefix>(row, 0)?, row.get::<_, u32>(1)?)),
    );
    let (prefix, number) = match found {
        Ok(found) => found,
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            return Err(DbError::NotFound {
                table: "project",
                id: project_id.to_string(),
            });
        }
        Err(e) => return Err(e.into()),
    };
    // next_task_no has a CHECK (> 0), so this only fails on a damaged file.
    TaskKey::new(prefix, number).ok_or(DbError::Sqlite(rusqlite::Error::IntegralValueOutOfRange(
        1, 0,
    )))
}

/// Inserts a task with the project's next key and raises the project's `next_task_no`, in one
/// write (see [`write`](super::write)), so keys are unique and gap-free per project even with
/// several writers. `build` gets the key and returns the row; its `project_id` must be
/// `project_id`.
///
/// # Errors
///
/// [`DbError::NotFound`] when the project doesn't exist; otherwise as [`super::insert`]. Nothing
/// is written and no number is used when it fails.
pub fn insert(
    conn: &Connection,
    id: TaskId,
    project_id: ProjectId,
    build: impl FnOnce(TaskKey) -> Task,
) -> Result<Record<Task>, DbError> {
    write(conn, |conn| {
        let task = build(next_key(conn, project_id)?);
        super::insert(conn, id, &task)
    })
}

/// Makes `task_id` wait on `depends_on_task_id`.
///
/// # Errors
///
/// [`DbError::DependencyCycle`] when the edge points at the task itself or the other task already
/// waits on this one, directly or through others; a [`Unique`](crate::Constraint::Unique)
/// violation when the edge exists; a foreign key violation when either task is missing.
pub fn add_dependency(
    conn: &Connection,
    id: TaskDependencyId,
    task_id: TaskId,
    depends_on_task_id: TaskId,
) -> Result<Record<TaskDependency>, DbError> {
    write(conn, |conn| {
        if would_close_cycle(conn, task_id, depends_on_task_id)? {
            return Err(DbError::DependencyCycle {
                table: TaskDependency::TABLE,
                from: task_id.to_string(),
                to: depends_on_task_id.to_string(),
            });
        }
        super::insert(
            conn,
            id,
            &TaskDependency {
                task_id,
                depends_on_task_id,
            },
        )
    })
}

/// Whether `task_id` waiting on `depends_on_task_id` would close a cycle.
///
/// # Errors
///
/// [`DbError::Sqlite`] when the query fails.
pub fn would_close_cycle(
    conn: &Connection,
    task_id: TaskId,
    depends_on_task_id: TaskId,
) -> Result<bool, DbError> {
    closes_cycle(
        conn,
        TaskDependency::TABLE,
        "task_id",
        "depends_on_task_id",
        &task_id.to_string(),
        &depends_on_task_id.to_string(),
    )
}
