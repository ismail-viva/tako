//! ULID id newtypes, one per table in the data model.
//!
//! Every table's primary key is a ULID stored as 26-character text (Crockford base32, upper
//! case). A separate type per table stops a task id being passed where a session id belongs.
//! tako-core is pure, so it never makes randomness or reads the clock: the daemon builds new
//! ids with [`TaskId::from_parts`] and friends, passing the current time and 80 random bits.

use std::fmt;
use std::str::FromStr;

use ulid::Ulid;

use crate::time::UnixMs;

/// The error from parsing an id that is not a valid ULID.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {table} id {value:?}: expected a 26-character ULID")]
pub struct ParseIdError {
    /// The table whose id was being parsed, e.g. `task`.
    pub table: &'static str,
    /// The text that failed to parse.
    pub value: String,
}

/// Mask for the 80 random bits of a ULID.
const RANDOM_MASK: u128 = (1 << 80) - 1;

macro_rules! id_types {
    ($($(#[$meta:meta])* $name:ident => $table:literal;)+) => {
        $(
            $(#[$meta])*
            #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
            pub struct $name(Ulid);

            impl $name {
                /// The table this id is the primary key of.
                pub const TABLE: &'static str = $table;

                /// Builds an id from its creation time and random bits.
                ///
                /// Only the low 80 bits of `random` are used. Times before the epoch become 0
                /// and times past the ULID range (year 10889) are clamped.
                #[must_use]
                pub fn from_parts(time: UnixMs, random: u128) -> Self {
                    let millis = u64::try_from(time.as_millis())
                        .unwrap_or(0)
                        .min(MAX_ULID_MILLIS);
                    Self(Ulid::from_parts(millis, random & RANDOM_MASK))
                }

                /// Wraps a ULID.
                #[must_use]
                pub const fn from_ulid(ulid: Ulid) -> Self {
                    Self(ulid)
                }

                /// The underlying ULID.
                #[must_use]
                pub const fn as_ulid(self) -> Ulid {
                    self.0
                }

                /// The creation time encoded in the id.
                #[must_use]
                pub fn timestamp(self) -> UnixMs {
                    // The ULID time field is 48 bits, so it always fits in an i64.
                    UnixMs::from_millis(i64::try_from(self.0.timestamp_ms()).unwrap_or(i64::MAX))
                }
            }

            impl fmt::Display for $name {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    fmt::Display::fmt(&self.0, f)
                }
            }

            impl FromStr for $name {
                type Err = ParseIdError;

                fn from_str(s: &str) -> Result<Self, Self::Err> {
                    parse_ulid(s).map(Self).ok_or_else(|| ParseIdError {
                        table: $table,
                        value: s.to_owned(),
                    })
                }
            }
        )+

        /// Every table in the data model, in the order the doc lists them.
        pub const TABLES: &[&str] = &[$($table),+];
    };
}

/// The largest time a ULID can hold: 2^48 - 1 milliseconds.
const MAX_ULID_MILLIS: u64 = (1 << 48) - 1;

/// Parses a ULID strictly: exactly 26 characters of upper-case Crockford base32 starting with
/// 0-7 (26 characters hold 130 bits, so a higher first digit overflows 128 bits), so that a
/// parsed id always prints back as the same text.
fn parse_ulid(s: &str) -> Option<Ulid> {
    let canonical = s.len() == 26
        && s.as_bytes()
            .first()
            .is_some_and(|b| (b'0'..=b'7').contains(b))
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b.is_ascii_uppercase() && !b"ILOU".contains(&b)));
    if !canonical {
        return None;
    }
    Ulid::from_string(s).ok()
}

id_types! {
    /// Id of a `project` row.
    ProjectId => "project";
    /// Id of a `workspace` row.
    WorkspaceId => "workspace";
    /// Id of an `agent` row.
    AgentId => "agent";
    /// Id of a `cli_adapter` row.
    CliAdapterId => "cli_adapter";
    /// Id of a `role` row.
    RoleId => "role";
    /// Id of a `stage_type` row (one of your own stage types).
    StageTypeId => "stage_type";
    /// Id of a `project_role_default` row.
    ProjectRoleDefaultId => "project_role_default";
    /// Id of a `prompt_template` row.
    PromptTemplateId => "prompt_template";
    /// Id of a `task` row.
    TaskId => "task";
    /// Id of a `task_dependency` row.
    TaskDependencyId => "task_dependency";
    /// Id of a `task_note` row.
    TaskNoteId => "task_note";
    /// Id of a `task_workspace` row.
    TaskWorkspaceId => "task_workspace";
    /// Id of a `task_workspace_agent` row (an assignment; foreign keys call it `assignment_id`).
    AssignmentId => "task_workspace_agent";
    /// Id of a `work_item` row.
    WorkItemId => "work_item";
    /// Id of a `work_item_dependency` row.
    WorkItemDependencyId => "work_item_dependency";
    /// Id of an `agent_session` row (foreign keys call it `session_id`).
    SessionId => "agent_session";
    /// Id of a `session_status_change` row.
    SessionStatusChangeId => "session_status_change";
    /// Id of a `transcript_entry` row.
    TranscriptEntryId => "transcript_entry";
    /// Id of a `terminal_snapshot` row.
    TerminalSnapshotId => "terminal_snapshot";
    /// Id of a `message` row.
    MessageId => "message";
    /// Id of a `delivery` row.
    DeliveryId => "delivery";
    /// Id of a `check_run` row.
    CheckRunId => "check_run";
    /// Id of an `approval` row.
    ApprovalId => "approval";
    /// Id of an `activity_log` row.
    ActivityLogId => "activity_log";
    /// Id of a `daemon_instance` row.
    DaemonInstanceId => "daemon_instance";
    /// Id of a `setting` row.
    SettingId => "setting";
    /// Id of a `keybinding` row.
    KeybindingId => "keybinding";
    /// Id of a `theme` row.
    ThemeId => "theme";
    /// Id of an `event_consumer` row.
    EventConsumerId => "event_consumer";
    /// Id of a `task_type` row.
    TaskTypeId => "task_type";
    /// Id of a `workflow_definition` row.
    WorkflowDefinitionId => "workflow_definition";
    /// Id of a `workflow_version` row.
    WorkflowVersionId => "workflow_version";
    /// Id of a `workflow_mapping` row.
    WorkflowMappingId => "workflow_mapping";
    /// Id of a `task_source` row.
    TaskSourceId => "task_source";
    /// Id of a `task_external_ref` row.
    TaskExternalRefId => "task_external_ref";
    /// Id of a `task_transition` row.
    TaskTransitionId => "task_transition";
    /// Id of an `intake_decision` row.
    IntakeDecisionId => "intake_decision";
    /// Id of an `execution_run` row.
    ExecutionRunId => "execution_run";
    /// Id of a `workspace_execution` row (a track).
    WorkspaceExecutionId => "workspace_execution";
    /// Id of a `stage_execution` row (one attempt of a stage).
    StageExecutionId => "stage_execution";
    /// Id of a `stage_file` row (one file an attempt changed).
    StageFileId => "stage_file";
    /// Id of a `task_commit` row (one commit on a task's branch in a workspace).
    TaskCommitId => "task_commit";
    /// Id of a `commit_file` row (one file a commit changed).
    CommitFileId => "commit_file";
    /// Id of an `uncommitted_file` row (one file changed in a worktree since its last commit).
    UncommittedFileId => "uncommitted_file";
    /// Id of an `agent_handoff` row.
    AgentHandoffId => "agent_handoff";
    /// Id of a `delivery_run` row.
    DeliveryRunId => "delivery_run";
    /// Id of a `delivery_step` row.
    DeliveryStepId => "delivery_step";
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::HashSet;

    #[test]
    fn one_id_type_per_table() {
        // The data model doc's heading says "Tables (29)"; work_mode and file_claim are gone, and steps 9.3, 9.4 and
        // 9.5 add 4, 4 and 6. Migration 26 adds stage_file and 27 adds the three
        // commit tables.
        assert_eq!(TABLES.len(), 47);
        let unique: HashSet<_> = TABLES.iter().collect();
        assert_eq!(unique.len(), TABLES.len());
    }

    #[test]
    fn known_ulid_round_trips() {
        let text = "01JF3Q8Z6M4N5P7R9S0T1V2W3X";
        let id: TaskId = text.parse().unwrap();
        assert_eq!(id.to_string(), text);
    }

    #[test]
    fn from_parts_keeps_time_and_masks_random() {
        let time = UnixMs::from_millis(1_797_155_696_789);
        let id = SessionId::from_parts(time, u128::MAX);
        assert_eq!(id.timestamp(), time);
        assert_eq!(id.as_ulid().random(), RANDOM_MASK);
        assert_eq!(
            SessionId::from_parts(UnixMs::from_millis(-5), 0).timestamp(),
            UnixMs::EPOCH
        );
    }

    #[test]
    fn ids_sort_by_creation_time() {
        let a = TaskId::from_parts(UnixMs::from_millis(1_000), u128::MAX);
        let b = TaskId::from_parts(UnixMs::from_millis(1_001), 0);
        assert!(a < b);
        assert!(a.to_string() < b.to_string());
    }

    #[test]
    fn rejects_non_canonical_text() {
        for bad in [
            "",
            "01JF3Q8Z6M4N5P7R9S0T1V2W3",   // 25 chars
            "01JF3Q8Z6M4N5P7R9S0T1V2W3XY", // 27 chars
            "01jf3q8z6m4n5p7r9s0t1v2w3x",  // lower case
            "01JF3Q8Z6M4N5P7R9S0T1V2W3I",  // I is not Crockford
            "81JF3Q8Z6M4N5P7R9S0T1V2W3X",  // overflows 128 bits
        ] {
            let err = bad.parse::<TaskId>().unwrap_err();
            assert_eq!(err.table, "task");
            assert_eq!(err.value, bad);
        }
    }

    proptest! {
        #[test]
        fn any_id_round_trips(millis in 0..=(MAX_ULID_MILLIS as i64), random: u128) {
            let id = WorkItemId::from_parts(UnixMs::from_millis(millis), random);
            let text = id.to_string();
            prop_assert_eq!(text.len(), 26);
            prop_assert_eq!(text.parse::<WorkItemId>(), Ok(id));
            prop_assert_eq!(id.timestamp().as_millis(), millis);
        }

        #[test]
        fn anything_that_parses_prints_back_unchanged(text in "[0-9A-Za-z]{26}") {
            if let Ok(id) = text.parse::<ApprovalId>() {
                prop_assert_eq!(id.to_string(), text);
            }
        }
    }
}
