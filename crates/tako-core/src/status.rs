//! Every status and kind value in the data model, one enum per value list.
//!
//! Each enum maps to its text form with `as_str`, parses with [`FromStr`], and lists its values
//! in `ALL`. [`ENUMS`] names every enum with the columns that use it, so tako-db can generate
//! the SQL `CHECK` constraints from here instead of repeating the lists.

use std::fmt;
use std::str::FromStr;

/// The error from parsing text that is not one of an enum's values.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {kind} {value:?}: expected one of {expected}")]
pub struct ParseEnumError {
    /// What was being parsed, e.g. `session status`.
    pub kind: &'static str,
    /// The text that failed to parse.
    pub value: String,
    /// The accepted values, comma separated.
    pub expected: String,
}

/// An enum stored as text, with a fixed list of values.
pub trait StringEnum: Copy + Eq + fmt::Debug + fmt::Display + FromStr + 'static {
    /// A readable name for error messages, e.g. `session status`.
    const KIND: &'static str;
    /// The `table.column` names that hold this enum.
    const COLUMNS: &'static [&'static str];
    /// Every value, in the order the data model lists them.
    const ALL: &'static [Self];
    /// The text of every value, in the same order as [`StringEnum::ALL`].
    const VALUES: &'static [&'static str];

    /// The text stored in the database.
    fn as_str(self) -> &'static str;
}

/// One enum's name, columns and values, for code that needs all of them (SQL `CHECK`s, docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnumInfo {
    /// The Rust type name, e.g. `LifecycleState`.
    pub type_name: &'static str,
    /// The `table.column` names that hold this enum.
    pub columns: &'static [&'static str],
    /// The text of every value.
    pub values: &'static [&'static str],
}

impl EnumInfo {
    /// The SQL `CHECK` body for `column`, e.g. `status IN ('todo', 'done')`.
    #[must_use]
    pub fn sql_check(&self, column: &str) -> String {
        let quoted: Vec<String> = self.values.iter().map(|v| format!("'{v}'")).collect();
        format!("{column} IN ({})", quoted.join(", "))
    }
}

macro_rules! string_enums {
    ($(
        $(#[$meta:meta])*
        $name:ident ($kind:literal) [$($column:literal),+ $(,)?] {
            $($(#[$vmeta:meta])* $variant:ident => $value:literal),+ $(,)?
        }
    )+) => {
        $(
            $(#[$meta])*
            #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
            pub enum $name {
                $(
                    #[doc = concat!("`", $value, "`")]
                    $(#[$vmeta])*
                    $variant,
                )+
            }

            impl $name {
                /// Every value, in the order the data model lists them.
                pub const ALL: &'static [Self] = &[$(Self::$variant),+];

                /// The text stored in the database.
                #[must_use]
                pub const fn as_str(self) -> &'static str {
                    match self {
                        $(Self::$variant => $value,)+
                    }
                }
            }

            impl StringEnum for $name {
                const KIND: &'static str = $kind;
                const COLUMNS: &'static [&'static str] = &[$($column),+];
                const ALL: &'static [Self] = $name::ALL;
                const VALUES: &'static [&'static str] = &[$($value),+];

                fn as_str(self) -> &'static str {
                    $name::as_str(self)
                }
            }

            impl fmt::Display for $name {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str(self.as_str())
                }
            }

            impl FromStr for $name {
                type Err = ParseEnumError;

                fn from_str(s: &str) -> Result<Self, Self::Err> {
                    match s {
                        $($value => Ok(Self::$variant),)+
                        _ => Err(ParseEnumError {
                            kind: $kind,
                            value: s.to_owned(),
                            expected: <Self as StringEnum>::VALUES.join(", "),
                        }),
                    }
                }
            }
        )+

        /// Every enum in this module with its columns and values, in data model order.
        pub const ENUMS: &[EnumInfo] = &[$(
            EnumInfo {
                type_name: stringify!($name),
                columns: <$name as StringEnum>::COLUMNS,
                values: <$name as StringEnum>::VALUES,
            }
        ),+];

        #[cfg(test)]
        /// Runs `$check` once per enum type, for generic tests.
        macro_rules! for_each_enum {
            ($check:ident) => { $($check::<$name>();)+ };
        }
    };
}

string_enums! {
    /// Where a project is in its life.
    ProjectStatus ("project status") ["project.status"] {
        /// The default for a new project.
        Backlog => "backlog",
        Planned => "planned",
        InProgress => "in_progress",
        Completed => "completed",
        Cancelled => "cancelled",
    }

    /// Whether a workspace's checkout is usable.
    WorkspaceStatus ("workspace status") ["workspace.status"] {
        Active => "active",
        /// The path was gone at startup.
        Missing => "missing",
        Archived => "archived",
    }

    /// An agent's standing role. Per-task roles are [`AssignmentRole`] and [`ProjectRole`].
    AgentRole ("agent role") ["agent.role"] {
        Developer => "developer",
        Tester => "tester",
        Reviewer => "reviewer",
        Planner => "planner",
        Designer => "designer",
        /// Any other role; the agent's title says what it is.
        Custom => "custom",
    }

    /// Whether an agent can be assigned. Runtime state is on the session.
    AgentStatus ("agent status") ["agent.status"] {
        Active => "active",
        Inactive => "inactive",
        Retired => "retired",
    }

    /// How agents share a workspace's checkout.
    WorktreeMode ("worktree mode") [
        "agent.default_worktree_mode",
        "task_workspace.worktree_mode",
        "task_workspace_agent.worktree_mode",
        "agent_session.worktree_mode",
    ] {
        /// The agent gets its own worktree and branch.
        Own => "own",
        /// Agents share one worktree on the task branch.
        Shared => "shared",
        /// Shared, with file claims to avoid clashes.
        SharedAware => "shared_aware",
    }

    /// How an agent CLI resumes a conversation.
    ResumeStrategy ("resume strategy") ["cli_adapter.resume_strategy"] {
        /// Tako picks the session id and passes it as a flag.
        Flag => "flag",
        /// Tako reads the CLI's session id from its output.
        Capture => "capture",
        /// The CLI cannot resume.
        None => "none",
    }

    /// The format of an agent CLI's transcript file.
    TranscriptFormat ("transcript format") ["cli_adapter.transcript_format"] {
        ClaudeJsonl => "claude_jsonl",
        CodexJsonl => "codex_jsonl",
        GeminiJson => "gemini_json",
        /// No transcript file; only the terminal output.
        PtyOnly => "pty_only",
    }

    /// The role a project default fills.
    ProjectRole ("project role") ["project_role_default.role"] {
        Planner => "planner",
        Lead => "lead",
        Developer => "developer",
        Tester => "tester",
        Reviewer => "reviewer",
    }

    /// What a prompt template is for.
    PromptTemplateKind ("prompt template kind") ["prompt_template.kind"] {
        Intake => "intake",
        Launch => "launch",
        Recap => "recap",
        ReviewSummary => "review_summary",
        Clarification => "clarification",
        DefinitionOfDone => "definition_of_done",
    }

    /// Where a task stands with you: one board column per state (step 9.4). The machine is
    /// [`crate::machine::lifecycle`].
    LifecycleState ("task lifecycle state") [
        "task.lifecycle_state",
        "task.blocked_from_state",
        "task_transition.from_state",
        "task_transition.to_state",
        "task_source.initial_state",
    ] {
        /// Imported or captured, waiting for intake.
        Inbox => "inbox",
        /// Intake done but needs your review, an answer or a priority.
        Backlog => "backlog",
        /// Approved and eligible for the scheduler.
        Ready => "ready",
        /// At least one workspace track is running.
        InProgress => "in_progress",
        /// A Human Approval stage or a delivery gate waits for you.
        AwaitingApproval => "awaiting_approval",
        /// A failure, dependency or permission needs you.
        Blocked => "blocked",
        /// Every execution and delivery requirement is met.
        Done => "done",
        /// Cancelled, rejected, duplicate or archived.
        Archived => "archived",
    }

    /// Who moved a task's lifecycle.
    TransitionActor ("transition actor") ["task_transition.actor_kind"] {
        Human => "human",
        Agent => "agent",
        /// An automation rule (a source policy or project setting).
        Rule => "rule",
        Scheduler => "scheduler",
        /// A source sync.
        Source => "source",
        /// The migration backfill.
        Migration => "migration",
    }

    /// Who made an intake decision.
    DecisionMaker ("decision maker") ["intake_decision.decided_by"] {
        /// The intake agent.
        Agent => "agent",
        Rule => "rule",
        Human => "human",
    }

    /// Who picked a workspace for a task.
    Recommender ("recommender") ["task_workspace.recommended_by"] {
        Ai => "ai",
        Human => "human",
    }

    /// Where tasks come from.
    TaskSourceKind ("task source kind") ["task_source.kind"] {
        Manual => "manual",
        Github => "github",
        Gitlab => "gitlab",
        Slack => "slack",
        Planio => "planio",
    }

    /// Where one execution run of a task stands (step 9.5).
    RunStatus ("run status") ["execution_run.status"] {
        Running => "running",
        Succeeded => "succeeded",
        Failed => "failed",
        Cancelled => "cancelled",
        /// A newer run replaced it (re-run or changes requested).
        Superseded => "superseded",
    }

    /// Where one workspace track of a run stands.
    TrackStatus ("track status") ["workspace_execution.status"] {
        Pending => "pending",
        Running => "running",
        /// Waiting on another workspace, an approval or a manual stage.
        Waiting => "waiting",
        Blocked => "blocked",
        Done => "done",
        Failed => "failed",
        Cancelled => "cancelled",
    }

    /// Which level of workflow resolution picked a track's workflow.
    ResolutionLevel ("resolution level") ["workspace_execution.resolved_from"] {
        /// The task's own override.
        Task => "task",
        /// The task source's override.
        Source => "source",
        /// The project's mapping for this workspace and type.
        ProjectWorkspace => "project_workspace",
        /// The workspace's default for the type.
        Workspace => "workspace",
        /// The project's default for the type.
        Project => "project",
        /// The task type's global default.
        Global => "global",
        /// The generic fallback.
        Fallback => "fallback",
        /// The old pipeline, for tasks running when the flow changed.
        Legacy => "legacy",
    }

    /// Where one attempt of a stage stands.
    StageStatus ("stage status") ["stage_execution.status"] {
        Pending => "pending",
        Running => "running",
        /// Waiting for you (manual start, approval gate, a question).
        Waiting => "waiting",
        Passed => "passed",
        Failed => "failed",
        Skipped => "skipped",
        Cancelled => "cancelled",
        TimedOut => "timed_out",
    }

    /// Where a task's delivery stands.
    DeliveryRunStatus ("delivery run status") ["delivery_run.status"] {
        Pending => "pending",
        Running => "running",
        AwaitingApproval => "awaiting_approval",
        Done => "done",
        Failed => "failed",
        Cancelled => "cancelled",
    }

    /// One step of the delivery pipeline, in pipeline order.
    DeliveryStepKind ("delivery step") ["delivery_step.step"] {
        ChangesReady => "changes_ready",
        MergeApproval => "merge_approval",
        Merge => "merge",
        Deploy => "deploy",
        Release => "release",
        Cleanup => "cleanup",
        Complete => "complete",
    }

    /// Where one delivery step stands.
    DeliveryStepStatus ("delivery step status") ["delivery_step.status"] {
        Pending => "pending",
        Running => "running",
        Passed => "passed",
        Failed => "failed",
        Skipped => "skipped",
    }

    /// What a task note records.
    TaskNoteKind ("task note kind") ["task_note.kind"] {
        Note => "note",
        Decision => "decision",
        Feedback => "feedback",
    }

    /// Where a task's work in one workspace stands.
    TaskWorkspaceStatus ("task workspace status") ["task_workspace.status"] {
        Pending => "pending",
        Active => "active",
        Ready => "ready",
        Merged => "merged",
        Abandoned => "abandoned",
    }

    /// An agent's role on one task in one workspace.
    AssignmentRole ("assignment role") ["task_workspace_agent.role"] {
        Developer => "developer",
        Tester => "tester",
        Reviewer => "reviewer",
        Lead => "lead",
    }

    /// Why an agent was taken off an assignment.
    UnassignedReason ("unassigned reason") ["task_workspace_agent.unassigned_reason"] {
        Finished => "finished",
        Removed => "removed",
        Reassigned => "reassigned",
        Failed => "failed",
    }

    /// What a work item asks for.
    WorkItemKind ("work item kind") ["work_item.kind"] {
        Implement => "implement",
        Test => "test",
        Review => "review",
        Fix => "fix",
        Verify => "verify",
    }

    /// Where a work item stands.
    WorkItemStatus ("work item status") ["work_item.status"] {
        Todo => "todo",
        InProgress => "in_progress",
        Done => "done",
        Failed => "failed",
        Blocked => "blocked",
        Cancelled => "cancelled",
    }

    /// The runtime state of an agent session.
    SessionStatus ("session status") [
        "agent_session.status",
        "session_status_change.from_status",
        "session_status_change.to_status",
    ] {
        Starting => "starting",
        Running => "running",
        Idle => "idle",
        WaitingApproval => "waiting_approval",
        Interrupted => "interrupted",
        Stopped => "stopped",
        Completed => "completed",
        Closed => "closed",
        Failed => "failed",
    }

    /// Why a session's process stopped.
    StopReason ("stop reason") ["agent_session.stop_reason"] {
        User => "user",
        Shutdown => "shutdown",
        Crash => "crash",
        Exited => "exited",
        Error => "error",
    }

    /// Why a session was closed for good.
    CloseReason ("close reason") ["agent_session.closed_reason"] {
        Cleared => "cleared",
        NewSession => "new_session",
        TaskFinished => "task_finished",
        Unassigned => "unassigned",
    }

    /// Who changed a session's status.
    StatusChangeActor ("status change actor") ["session_status_change.actor_type"] {
        Daemon => "daemon",
        User => "user",
        Agent => "agent",
    }

    /// What a transcript entry holds.
    TranscriptKind ("transcript kind") ["transcript_entry.kind"] {
        UserInput => "user_input",
        AssistantText => "assistant_text",
        Thinking => "thinking",
        ToolCall => "tool_call",
        ToolResult => "tool_result",
        MessageIn => "message_in",
        MessageOut => "message_out",
        Permission => "permission",
        Error => "error",
        Summary => "summary",
        System => "system",
    }

    /// Who a message is addressed to.
    MessageTarget ("message target") ["message.to_kind"] {
        Agent => "agent",
        Task => "task",
        Workspace => "workspace",
        User => "user",
    }

    /// How a message is delivered: urgent interrupts, normal waits for an idle prompt.
    MessagePriority ("message priority") ["message.priority"] {
        Urgent => "urgent",
        Normal => "normal",
    }

    /// How a new task gets written.
    TaskCreateMode ("task create mode") ["task.create_mode"] {
        /// The Writer turns your words into a complete task.
        Rewrite => "rewrite",
        /// The Analyst asks you about the goal first, then writes the task.
        Goal => "goal",
    }

    /// What a message is for. Prompts and nudges come from Tako itself: they are typed whole,
    /// as they are, while a long `message` is typed as a pointer to `tako inbox`.
    MessageKind ("message kind") ["message.kind"] {
        /// Someone wrote it: you, an agent, or a note about commits.
        Message => "message",
        /// What a session was started for: its stage or the task to write.
        Prompt => "prompt",
        /// A reminder to an agent that stopped before finishing its stage.
        Nudge => "nudge",
    }

    /// Where one delivery of a message stands.
    DeliveryState ("delivery state") ["delivery.state"] {
        Queued => "queued",
        Pasting => "pasting",
        Delivered => "delivered",
        Read => "read",
        Failed => "failed",
    }

    /// What a check run checks.
    CheckKind ("check kind") ["check_run.kind"] {
        Test => "test",
        Review => "review",
        Build => "build",
        Lint => "lint",
        FinalVerification => "final_verification",
    }

    /// Where a check run stands.
    CheckStatus ("check status") ["check_run.status"] {
        Pending => "pending",
        Running => "running",
        Passed => "passed",
        Failed => "failed",
        Error => "error",
    }

    /// What an approval asks you about.
    ApprovalType ("approval type") ["approval.type"] {
        Clarification => "clarification",
        Plan => "plan",
        Work => "work",
        Merge => "merge",
        Permission => "permission",
        Blocker => "blocker",
        Failure => "failure",
        Delivered => "delivered",
    }

    /// Where an approval stands.
    ApprovalStatus ("approval status") ["approval.status"] {
        Pending => "pending",
        Approved => "approved",
        ChangesRequested => "changes_requested",
        Rejected => "rejected",
        Answered => "answered",
        Acknowledged => "acknowledged",
        Cancelled => "cancelled",
        Stale => "stale",
    }

    /// The kind of entity an activity log entry is about.
    EntityType ("entity type") ["activity_log.entity_type"] {
        Project => "project",
        Workspace => "workspace",
        Agent => "agent",
        Task => "task",
        WorkItem => "work_item",
        Session => "session",
        Message => "message",
        CheckRun => "check_run",
        Approval => "approval",
        Setting => "setting",
    }

    /// Who did what an activity log entry records.
    ActivityActor ("activity actor") ["activity_log.actor_type"] {
        User => "user",
        Agent => "agent",
        Daemon => "daemon",
        Cli => "cli",
    }

    /// The level a setting applies at. Lookup goes agent, workspace, project, global.
    SettingScope ("setting scope") ["setting.scope"] {
        Global => "global",
        Project => "project",
        Workspace => "workspace",
        Agent => "agent",
        /// A task source (step 9.3; read once sources exist).
        Source => "source",
        /// One task (step 9.3; read once task settings exist).
        Task => "task",
    }

    /// Where a workflow definition belongs.
    WorkflowScope ("workflow scope") ["workflow_definition.scope"] {
        Global => "global",
        Project => "project",
        Workspace => "workspace",
        Source => "source",
        /// A task-level override: a private copy that never changes the shared definition.
        Task => "task",
    }

    /// Where a workflow version is in its life. Published versions never change.
    WorkflowVersionStatus ("workflow version status") ["workflow_version.status"] {
        Draft => "draft",
        Published => "published",
        /// Kept for runs that snapshotted it; new runs don't use it.
        Retired => "retired",
    }

    /// The level a workflow mapping sets a task type's workflow at.
    WorkflowMappingLevel ("workflow mapping level") ["workflow_mapping.level"] {
        Source => "source",
        /// A project's choice for one workspace (scope id is the workspace).
        ProjectWorkspace => "project_workspace",
        /// The workspace's own default.
        Workspace => "workspace",
        Project => "project",
    }

    /// Where a keybinding applies.
    KeyContext ("key context") ["keybinding.context"] {
        Global => "global",
        Dashboard => "dashboard",
        TaskList => "task_list",
        Task => "task",
        Terminal => "terminal",
        Watch => "watch",
        Approval => "approval",
    }

    /// Whether a theme is dark or light.
    ThemeBase ("theme base") ["theme.base"] {
        Dark => "dark",
        Light => "light",
    }
}

impl Default for ProjectStatus {
    /// `backlog`, the data model's default.
    fn default() -> Self {
        Self::Backlog
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};

    /// Every status and kind column in the data model doc with its listed values, copied from
    /// the doc. The tests check the enums match this exactly.
    const DOC: &[(&str, &str)] = &[
        (
            "project.status",
            "backlog, planned, in_progress, completed, cancelled",
        ),
        ("workspace.status", "active, missing, archived"),
        (
            "agent.role",
            "developer, tester, reviewer, planner, designer, custom",
        ),
        ("agent.status", "active, inactive, retired"),
        ("agent.default_worktree_mode", "own, shared, shared_aware"),
        ("cli_adapter.resume_strategy", "flag, capture, none"),
        (
            "cli_adapter.transcript_format",
            "claude_jsonl, codex_jsonl, gemini_json, pty_only",
        ),
        (
            "project_role_default.role",
            "planner, lead, developer, tester, reviewer",
        ),
        (
            "prompt_template.kind",
            "intake, launch, recap, review_summary, clarification, definition_of_done",
        ),
        ("task_note.kind", "note, decision, feedback"),
        ("task_workspace.worktree_mode", "own, shared, shared_aware"),
        (
            "task_workspace.status",
            "pending, active, ready, merged, abandoned",
        ),
        (
            "task_workspace_agent.role",
            "developer, tester, reviewer, lead",
        ),
        (
            "task_workspace_agent.worktree_mode",
            "own, shared, shared_aware",
        ),
        (
            "task_workspace_agent.unassigned_reason",
            "finished, removed, reassigned, failed",
        ),
        ("work_item.kind", "implement, test, review, fix, verify"),
        (
            "work_item.status",
            "todo, in_progress, done, failed, blocked, cancelled",
        ),
        (
            "agent_session.status",
            "starting, running, idle, waiting_approval, interrupted, stopped, completed, closed, failed",
        ),
        (
            "agent_session.stop_reason",
            "user, shutdown, crash, exited, error",
        ),
        ("agent_session.worktree_mode", "own, shared, shared_aware"),
        (
            "agent_session.closed_reason",
            "cleared, new_session, task_finished, unassigned",
        ),
        (
            "session_status_change.from_status",
            "starting, running, idle, waiting_approval, interrupted, stopped, completed, closed, failed",
        ),
        (
            "session_status_change.to_status",
            "starting, running, idle, waiting_approval, interrupted, stopped, completed, closed, failed",
        ),
        ("session_status_change.actor_type", "daemon, user, agent"),
        (
            "transcript_entry.kind",
            "user_input, assistant_text, thinking, tool_call, tool_result, message_in, message_out, permission, error, summary, system",
        ),
        ("message.to_kind", "agent, task, workspace, user"),
        ("message.priority", "urgent, normal"),
        ("message.kind", "message, prompt, nudge"),
        ("task.create_mode", "rewrite, goal"),
        ("delivery.state", "queued, pasting, delivered, read, failed"),
        (
            "check_run.kind",
            "test, review, build, lint, final_verification",
        ),
        (
            "check_run.status",
            "pending, running, passed, failed, error",
        ),
        (
            "approval.type",
            "clarification, plan, work, merge, permission, blocker, failure, delivered",
        ),
        (
            "approval.status",
            "pending, approved, changes_requested, rejected, answered, acknowledged, cancelled, stale",
        ),
        (
            "activity_log.entity_type",
            "project, workspace, agent, task, work_item, session, message, check_run, approval, setting",
        ),
        ("activity_log.actor_type", "user, agent, daemon, cli"),
        (
            "task.lifecycle_state",
            "inbox, backlog, ready, in_progress, awaiting_approval, blocked, done, archived",
        ),
        (
            "task.blocked_from_state",
            "inbox, backlog, ready, in_progress, awaiting_approval, blocked, done, archived",
        ),
        (
            "task_transition.from_state",
            "inbox, backlog, ready, in_progress, awaiting_approval, blocked, done, archived",
        ),
        (
            "task_transition.to_state",
            "inbox, backlog, ready, in_progress, awaiting_approval, blocked, done, archived",
        ),
        (
            "task_source.initial_state",
            "inbox, backlog, ready, in_progress, awaiting_approval, blocked, done, archived",
        ),
        (
            "task_transition.actor_kind",
            "human, agent, rule, scheduler, source, migration",
        ),
        ("intake_decision.decided_by", "agent, rule, human"),
        ("task_workspace.recommended_by", "ai, human"),
        ("task_source.kind", "manual, github, gitlab, slack, planio"),
        (
            "execution_run.status",
            "running, succeeded, failed, cancelled, superseded",
        ),
        (
            "workspace_execution.status",
            "pending, running, waiting, blocked, done, failed, cancelled",
        ),
        (
            "workspace_execution.resolved_from",
            "task, source, project_workspace, workspace, project, global, fallback, legacy",
        ),
        (
            "stage_execution.status",
            "pending, running, waiting, passed, failed, skipped, cancelled, timed_out",
        ),
        (
            "delivery_run.status",
            "pending, running, awaiting_approval, done, failed, cancelled",
        ),
        (
            "delivery_step.step",
            "changes_ready, merge_approval, merge, deploy, release, cleanup, complete",
        ),
        (
            "delivery_step.status",
            "pending, running, passed, failed, skipped",
        ),
        (
            "setting.scope",
            "global, project, workspace, agent, source, task",
        ),
        (
            "workflow_definition.scope",
            "global, project, workspace, source, task",
        ),
        ("workflow_version.status", "draft, published, retired"),
        (
            "workflow_mapping.level",
            "source, project_workspace, workspace, project",
        ),
        (
            "keybinding.context",
            "global, dashboard, task_list, task, terminal, watch, approval",
        ),
        ("theme.base", "dark, light"),
    ];

    #[test]
    fn every_doc_column_has_exactly_its_values() {
        let mut by_column = BTreeMap::new();
        for info in ENUMS {
            for column in info.columns {
                let previous = by_column.insert(*column, info);
                assert!(previous.is_none(), "{column} is claimed by two enums");
            }
        }
        for (column, listed) in DOC {
            let info = by_column
                .remove(column)
                .unwrap_or_else(|| panic!("no enum for {column}"));
            let expected: Vec<&str> = listed.split(", ").collect();
            assert_eq!(
                info.values,
                expected.as_slice(),
                "{column} ({})",
                info.type_name
            );
        }
        assert!(
            by_column.is_empty(),
            "enum columns not in the doc: {by_column:?}"
        );
    }

    #[test]
    fn each_value_list_has_one_enum() {
        let mut seen = HashSet::new();
        for info in ENUMS {
            assert!(
                seen.insert(info.values),
                "{} repeats another enum",
                info.type_name
            );
        }
        let names: HashSet<_> = ENUMS.iter().map(|info| info.type_name).collect();
        assert_eq!(names.len(), ENUMS.len());
    }

    fn round_trips<E: StringEnum>()
    where
        E::Err: fmt::Debug,
    {
        assert_eq!(E::ALL.len(), E::VALUES.len(), "{}", E::KIND);
        let unique: HashSet<_> = E::VALUES.iter().collect();
        assert_eq!(unique.len(), E::VALUES.len(), "{} repeats a value", E::KIND);
        for (value, text) in E::ALL.iter().zip(E::VALUES) {
            assert_eq!(value.as_str(), *text);
            assert_eq!(value.to_string(), *text);
            match text.parse::<E>() {
                Ok(parsed) => assert_eq!(parsed, *value),
                Err(err) => panic!("{text} did not parse as {}: {err:?}", E::KIND),
            }
            // Parsing is exact: no case folding or trimming.
            assert!(text.to_uppercase().parse::<E>().is_err());
            assert!(format!(" {text}").parse::<E>().is_err());
            assert!(text.chars().all(|c| c.is_ascii_lowercase() || c == '_'));
        }
        assert!("".parse::<E>().is_err());
    }

    #[test]
    fn every_enum_round_trips() {
        for_each_enum!(round_trips);
    }

    #[test]
    fn parse_error_names_the_kind_and_choices() {
        let err = "nope".parse::<TaskNoteKind>().unwrap_err();
        assert_eq!(err.kind, "task note kind");
        assert_eq!(
            err.to_string(),
            "invalid task note kind \"nope\": expected one of note, decision, feedback"
        );
    }

    #[test]
    fn sql_check_lists_every_value() {
        let info = ENUMS
            .iter()
            .find(|info| info.type_name == "ThemeBase")
            .unwrap();
        assert_eq!(info.sql_check("base"), "base IN ('dark', 'light')");
    }

    #[test]
    fn counts_match_the_plan() {
        assert_eq!(SessionStatus::ALL.len(), 9);
        assert_eq!(WorkItemStatus::ALL.len(), 6);
        assert_eq!(ProjectStatus::default(), ProjectStatus::Backlog);
    }
}
