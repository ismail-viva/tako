//! Execution tracking for the multi-workspace flow (step 9.5): runs, one track per task
//! workspace, stage attempts, agent handoffs, and delivery runs with their steps.
//!
//! A stage start is claimed by inserting its `stage_execution` row: the unique key
//! (track, stage, attempt) refuses a second start of the same attempt, after a restart too. A
//! retry or a loop back is a new attempt of the same stage, never a new run.

use tako_core::UnixMs;
use tako_core::ids::{
    AgentHandoffId, AgentId, DeliveryRunId, DeliveryStepId, ExecutionRunId, SessionId,
    StageExecutionId, StageFileId, TaskId, TaskWorkspaceId, WorkflowVersionId,
    WorkspaceExecutionId,
};
use tako_core::status::{
    DeliveryRunStatus, DeliveryStepKind, DeliveryStepStatus, FileChangeKind, ResolutionLevel,
    RunStatus, StageStatus, TrackStatus,
};

use super::table_row;

table_row! {
    /// One execution attempt of a whole task; at most one runs at a time.
    ExecutionRun = "execution_run", id ExecutionRunId {
        /// The task (cascade).
        task_id: TaskId,
        /// 1, 2, 3... per task.
        run_no: u32,
        /// Running, succeeded, failed, cancelled or superseded.
        status: RunStatus,
        /// Why it started (first run, re-run, changes requested...).
        reason: Option<String>,
        /// When its first stage started.
        started_at: Option<UnixMs>,
        /// When it ended.
        finished_at: Option<UnixMs>,
    }
}

table_row! {
    /// One task workspace's track in a run, on a snapshotted workflow version.
    WorkspaceExecution = "workspace_execution", id WorkspaceExecutionId {
        /// The run (cascade).
        run_id: ExecutionRunId,
        /// The task workspace (cascade).
        task_workspace_id: TaskWorkspaceId,
        /// The workflow version it runs; never changes once set.
        workflow_version_id: WorkflowVersionId,
        /// Which resolution level picked it.
        resolved_from: ResolutionLevel,
        /// Where the track stands.
        status: TrackStatus,
        /// Percent of required stages done.
        progress: u32,
        /// The stage it is on.
        current_stage_key: Option<String>,
        /// When it started.
        started_at: Option<UnixMs>,
        /// When it ended.
        finished_at: Option<UnixMs>,
    }
}

table_row! {
    /// One attempt of one stage in a track.
    StageExecution = "stage_execution", id StageExecutionId {
        /// The track (cascade).
        workspace_execution_id: WorkspaceExecutionId,
        /// The stage's key in the graph.
        stage_key: String,
        /// 1, 2, 3... per stage in the track.
        attempt: u32,
        /// The agent that ran it (set null).
        agent_id: Option<AgentId>,
        /// The task + workspace + agent session it ran in (set null).
        session_id: Option<SessionId>,
        /// Where the attempt stands.
        status: StageStatus,
        /// A named result it reported.
        result: Option<String>,
        /// JSON object of what went into its prompt.
        inputs_json: String,
        /// JSON object of what it produced.
        outputs_json: String,
        /// JSON array of artifacts (files, links).
        artifacts_json: String,
        /// Why it failed.
        error: Option<String>,
        /// When it started.
        started_at: Option<UnixMs>,
        /// When it ended.
        finished_at: Option<UnixMs>,
        /// When a running attempt counts as failed.
        deadline_at: Option<UnixMs>,
        /// The handoff it was given, as it read it.
        received: String,
        /// The commit its worktree was on when it started.
        start_commit: Option<String>,
        /// The commit its worktree was on when it ended.
        end_commit: Option<String>,
    }
}

table_row! {
    /// One file an attempt changed, against the commit it started from.
    StageFile = "stage_file", id StageFileId {
        /// The attempt (cascade).
        stage_execution_id: StageExecutionId,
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
    /// Work passed from one stage to the next, with a summary for a different agent.
    AgentHandoff = "agent_handoff", id AgentHandoffId {
        /// The stage that handed off (cascade).
        from_stage_execution_id: StageExecutionId,
        /// The stage that took it over, once it exists (cascade).
        to_stage_execution_id: Option<StageExecutionId>,
        /// Who handed off (set null).
        from_agent_id: Option<AgentId>,
        /// Who takes over (set null).
        to_agent_id: Option<AgentId>,
        /// What the next agent needs to know.
        summary: String,
        /// JSON array of artifacts passed on.
        artifacts_json: String,
    }
}

table_row! {
    /// One delivery of a task: its pipeline snapshot and where it stands.
    DeliveryRun = "delivery_run", id DeliveryRunId {
        /// The task (cascade).
        task_id: TaskId,
        /// The execution run it delivers (set null).
        run_id: Option<ExecutionRunId>,
        /// JSON object: the delivery pipeline as it was when delivery began.
        pipeline_json: String,
        /// Where it stands.
        status: DeliveryRunStatus,
        /// When it started.
        started_at: Option<UnixMs>,
        /// When it ended.
        finished_at: Option<UnixMs>,
    }
}

table_row! {
    /// One step of a delivery, per workspace or for the whole task.
    DeliveryStep = "delivery_step", id DeliveryStepId {
        /// The delivery (cascade).
        delivery_run_id: DeliveryRunId,
        /// The workspace, or none for a step of the whole task (cascade).
        task_workspace_id: Option<TaskWorkspaceId>,
        /// Which step.
        step: DeliveryStepKind,
        /// Order within the delivery.
        position: u32,
        /// Where it stands.
        status: DeliveryStepStatus,
        /// JSON object: branch, merge commit, CI checks, environment, tag...
        detail_json: String,
        /// When it started.
        started_at: Option<UnixMs>,
        /// When it ended.
        finished_at: Option<UnixMs>,
    }
}
